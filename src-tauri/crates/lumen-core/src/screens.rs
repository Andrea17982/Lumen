use base64::Engine;
use lumen_browser::root_of;
#[cfg(test)]
use lumen_browser::save;
#[cfg(test)]
use lumen_browser::DIR;
pub use lumen_browser::{is_image, list, save_mcp_image, CaptureTarget, Screenshot};
use std::path::Path;

#[crate::command]
pub async fn capture_targets() -> Result<Vec<CaptureTarget>, String> {
    lumen_browser::capture_targets().await
}
#[crate::command]
pub async fn capture_screenshot(
    folder: String,
    window: Option<u32>,
    label: String,
    point: Option<(i32, i32)>,
) -> Result<Screenshot, String> {
    lumen_browser::capture_screenshot(folder, window, label, point).await
}
#[crate::command]
pub fn save_pasted_image(
    core: crate::CoreRef<'_>,
    data: String,
    mime: String,
) -> Result<String, String> {
    lumen_browser::save_pasted_image(&core.root, data, mime)
}

/// Stores a file the user attached (picked or dropped) in Lumen's private app-data directory.
/// Only the file name's last component is kept, and a unique prefix prevents any overwrite.
#[crate::command]
pub fn save_attachment(
    core: crate::CoreRef<'_>,
    data: String,
    name: String,
) -> Result<String, String> {
    if data.len() > 32 * 1024 * 1024 {
        return Err("The file exceeds the 24 MB limit".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "The file could not be decoded")?;
    if bytes.len() > 24 * 1024 * 1024 {
        return Err("The file exceeds the 24 MB limit".into());
    }
    let clean = attachment_name(&name);
    let dir = core.root.join("attachments");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}-{clean}", uuid::Uuid::new_v4()));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// A long name keeps its last 100 characters: the ending tells an imported issue, which is
/// untrusted, from an ordinary file.
pub(crate) fn attachment_name(name: &str) -> String {
    let clean: Vec<char> = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let clean: String = clean[clean.len().saturating_sub(100)..].iter().collect();
    match clean.trim_matches([' ', '.']) {
        "" => "file".into(),
        clean => clean.into(),
    }
}

/// The image as a `data:` URL; the webview CSP allows `data:` images only.
fn data_url(file: &Path, bytes: &[u8]) -> String {
    let mime = match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[crate::command]
pub fn attachment_image_data(folder: String, path: String) -> Result<String, String> {
    let root = root_of(&folder)?;
    let file = crate::context::attachment_path(&root, &path)?;
    if !is_image(&path) {
        return Err("This attachment is not an image".into());
    }
    // Checked before reading, so a huge file is never loaded.
    let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
    if size > 12 * 1024 * 1024 {
        return Err("Image preview is limited to 12 MB".into());
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    if bytes.len() > 12 * 1024 * 1024 {
        return Err("Image preview is limited to 12 MB".into());
    }
    Ok(data_url(&file, &bytes))
}

#[crate::command]
pub async fn list_screenshots(folder: String) -> Result<Vec<Screenshot>, String> {
    Ok(list(&root_of(&folder)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_browser_captures_never_overwrite_each_other() {
        let f = crate::test_support::Fixture::new();
        let root = f.directory("captures");
        let files = std::thread::scope(|threads| {
            let jobs = (0..16)
                .map(|_| {
                    let root = root.clone();
                    threads.spawn(move || {
                        save(
                            &root,
                            &xcap::image::RgbaImage::new(2, 2),
                            "Moli",
                            "Moli".into(),
                        )
                        .unwrap()
                        .path
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|job| job.join().unwrap())
                .collect::<std::collections::HashSet<_>>()
        });
        assert_eq!(files.len(), 16);
        assert_eq!(list(&root).len(), 16);
        assert!(files.iter().all(|file| root.join(file).is_file()));
    }

    #[test]
    fn saves_lists_and_confines_screenshots_to_their_folder() {
        let root = std::env::temp_dir().join(format!("lumen-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = dunce::canonicalize(&root).unwrap();
        let image = xcap::image::RgbaImage::new(360, 640);
        let shot = save(&root, &image, " Portrait ", "Screen".into()).unwrap();
        assert_eq!(
            (shot.width, shot.height, shot.label.as_str()),
            (360, 640, "Portrait")
        );
        assert!(root.join(DIR).join(".gitignore").is_file());
        assert_eq!(list(&root), vec![shot.clone()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Real capture of the primary screen and of the first listed window on this machine.
    #[tokio::test]
    #[ignore]
    async fn live_capture_screen_and_window() {
        let root = std::env::temp_dir().join(format!("lumen-live-shots-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = dunce::canonicalize(&root).unwrap();
        let monitor = xcap::Monitor::all()
            .unwrap()
            .into_iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .unwrap();
        let shot = save(
            &root,
            &monitor.capture_image().unwrap(),
            "",
            "Screen".into(),
        )
        .unwrap();
        println!("screen {}x{} {}", shot.width, shot.height, shot.path);
        let targets = capture_targets().await.unwrap();
        println!(
            "{} windows, first: {:?}",
            targets.len(),
            targets.first().map(|t| &t.title)
        );
        if let Some(t) = targets.first() {
            let w = xcap::Window::all()
                .unwrap()
                .into_iter()
                .find(|w| w.id().ok() == Some(t.id))
                .unwrap();
            let shot = save(&root, &w.capture_image().unwrap(), "", t.title.clone()).unwrap();
            println!("window {}x{} {}", shot.width, shot.height, shot.label);
        }
        assert_eq!(list(&root).len(), 1 + targets.len().min(1));
        let _ = std::fs::remove_dir_all(&root);
    }
}
