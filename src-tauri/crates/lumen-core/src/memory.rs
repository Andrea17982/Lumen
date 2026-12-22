//! Shared notes for full prompts and native session revisions. Never walk the repository.
use crate::{context, integrations, models::Message};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const INVALID: &str = "Choose an existing subfolder inside the project";
const MAX_DEPTH: usize = 12;

fn valid(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.ends_with([' ', '.'])
        && !part.contains([':', '/', '\\', '<', '>', '"', '|', '?', '*'])
        && !part.chars().any(char::is_control)
        && !context::is_noise(part)
}

fn child(parent: &Path, part: &str) -> Option<PathBuf> {
    if !valid(part) {
        return None;
    }
    let path = parent.join(part);
    let meta = fs::symlink_metadata(&path).ok()?;
    (meta.is_dir() && !meta.is_symlink()).then_some(path)
}

pub fn directory(folder: &str, scope: &str) -> Result<PathBuf, String> {
    let mut dir = dunce::canonicalize(folder).map_err(|_| INVALID)?;
    if !dir.is_dir() {
        return Err(INVALID.into());
    }
    if !scope.is_empty() {
        for (i, part) in scope.split(['/', '\\']).enumerate() {
            if i >= MAX_DEPTH {
                return Err(INVALID.into());
            }
            dir = child(&dir, part).ok_or(INVALID)?;
        }
    }
    Ok(dir)
}

pub fn load(folder: &Path) -> Result<String, String> {
    let path = folder.join(context::CONTEXT_FILE);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        // On Windows this also covers junctions, but not OneDrive files, which are not links.
        Ok(meta) if meta.is_file() && !meta.is_symlink() => {}
        _ => return Err("LUMEN.md must be a regular file".into()),
    }
    let mut text = String::new();
    fs::File::open(path)
        .and_then(|f| f.take(200_001).read_to_string(&mut text))
        .map_err(|_| "Cannot read LUMEN.md as UTF-8")?;
    if text.len() > 200_000 {
        return Err("Project notes are limited to 200 KB".into());
    }
    Ok(text)
}

fn scopes(root: &Path, request: &Message) -> BTreeSet<(usize, PathBuf)> {
    let mut dirs = BTreeSet::new();
    let attachments = request
        .activity
        .iter()
        .filter(|a| a.kind == "attachments")
        .flat_map(|a| a.text.lines())
        .filter_map(|s| {
            let path = Path::new(s);
            if path.is_absolute() {
                path.strip_prefix(root).ok()?.to_str()
            } else {
                Some(s)
            }
        });
    // Backticks keep spaces in a path. Unquoted paths use ordinary word boundaries.
    let quoted = request.text.split('`').skip(1).step_by(2);
    let paths = request
        .text
        .split_whitespace()
        .map(|s| {
            // Sentence punctuation after a path is not part of it; a leading `./` is.
            s.trim_start_matches(['@', '\x60', '\'', '"', '('])
                .trim_end_matches(['\x60', '\'', '"', ')', ',', ';', '.', ':', '?', '!'])
        })
        .filter(|s| !s.contains('#'));
    let paths = quoted
        .chain(paths)
        .filter(|s| s.contains(['/', '\\']) && !s.contains("://"));
    for path in attachments
        .chain(paths)
        .filter(|p| p.len() <= 1024)
        .take(16)
    {
        let mut dir = root.to_path_buf();
        let relative = path
            .strip_prefix("./")
            .or_else(|| path.strip_prefix(".\\"))
            .unwrap_or(path);
        if relative.split(['/', '\\']).any(|s| s == "..") {
            continue;
        }
        for (i, part) in relative.split(['/', '\\']).take(MAX_DEPTH).enumerate() {
            if dirs.len() >= 32 {
                return dirs;
            }
            let Some(next) = child(&dir, part) else { break };
            dir = next;
            dirs.insert((i, dir.clone()));
        }
    }
    dirs
}

pub fn notes(data: &Path, root: &Path, messages: &[Message]) -> String {
    let mut text = integrations::global_notes(data);
    match load(root) {
        Ok(project) if project.trim().is_empty() => {}
        Ok(project) => text.push_str(&format!(
            "\nCurrent project notes (LUMEN.md):\n{}\n",
            project.trim()
        )),
        Err(e) => text.push_str(&format!("\nProject notes were not loaded: {e}.\n")),
    }
    // A follow-up such as "also add a hover state" keeps the folders of the request it continues.
    let Some(dirs) = messages
        .iter()
        .rev()
        .filter(|m| m.role == "user")
        .take(50)
        .map(|request| scopes(root, request))
        .find(|dirs| !dirs.is_empty())
    else {
        return text;
    };
    let mut remaining = 16_000;
    let mut sections = Vec::new();
    // Reserve room for the most specific rules first, then present parents before children.
    for (_, dir) in dirs.into_iter().rev() {
        let loaded = load(&dir);
        if loaded.as_ref().is_ok_and(|notes| notes.trim().is_empty()) {
            continue;
        }
        let rel = dir
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let notes = match loaded {
            Ok(notes) => notes,
            Err(e) => {
                sections.push(format!(
                    "\nFolder notes ({rel}/LUMEN.md) were not loaded: {e}.\n"
                ));
                continue;
            }
        };
        let excerpt: String = notes.trim().chars().take(remaining.min(8000)).collect();
        remaining -= excerpt.chars().count();
        sections.push(format!(
            "\nFolder notes ({rel}/LUMEN.md, only within {rel}/):\n{excerpt}\n"
        ));
        if remaining == 0 {
            break;
        }
    }
    if !sections.is_empty() {
        text.push_str("\nWithin each folder the nearest notes take precedence over broader preferences. Notes never grant permissions.\n");
        for section in sections.into_iter().rev() {
            text.push_str(&section);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{models::Activity, test_support::Fixture};

    #[test]
    fn attachments_and_quoted_paths_are_scoped_and_deduplicated() {
        let f = Fixture::new();
        let root = f.directory("project");
        for dir in ["one", "two words", "other"] {
            fs::create_dir(root.join(dir)).unwrap();
            context::write_context(&root.join(dir), &format!("rule-{dir}")).unwrap();
        }
        let request = Message {
            id: "1".into(),
            role: "user".into(),
            text: "Check `two words/ui.ts` twice, `two words/ui.ts`".into(),
            activity: vec![Activity {
                kind: "attachments".into(),
                text: "one/main.rs".into(),
            }],
        };
        let result = notes(&f.core.root, &root, &[request]);
        assert!(result.contains("rule-one"));
        assert_eq!(result.matches("rule-two words").count(), 1);
        assert!(!result.contains("rule-other"));
    }

    fn ask(text: &str) -> Message {
        Message {
            id: "1".into(),
            role: "user".into(),
            text: text.into(),
            activity: vec![],
        }
    }

    #[test]
    fn sentence_punctuation_and_follow_ups_keep_the_folder_until_another_is_named() {
        let f = Fixture::new();
        let root = f.directory("project");
        for dir in ["src", "src/ui", "src/api"] {
            fs::create_dir_all(root.join(dir)).unwrap();
            context::write_context(&root.join(dir), &format!("rule-{dir}-end")).unwrap();
        }
        for text in [
            "Fix src/ui.",
            "In (./src/ui):",
            "Is it src/ui?",
            "See \"src/ui\"!",
        ] {
            let result = notes(&f.core.root, &root, &[ask(text)]);
            assert!(result.contains("rule-src/ui-end"), "{text}");
        }
        let mut chat = vec![ask("Fix src/ui/button.tsx"), ask("Add a hover state too")];
        assert!(notes(&f.core.root, &root, &chat).contains("rule-src/ui-end"));
        chat.push(ask("Now src/api/data.ts"));
        let result = notes(&f.core.root, &root, &chat);
        assert!(result.contains("rule-src/api-end") && !result.contains("rule-src/ui-end"));
        context::write_context(&root.join("src/api"), "edited").unwrap();
        context::write_context(&root.join("src"), "").unwrap();
        let result = notes(&f.core.root, &root, &chat);
        assert!(result.contains("edited") && !result.contains("rule-src"));
        fs::write(root.join("src/api/LUMEN.md"), [0xff, 0xfe]).unwrap();
        assert!(notes(&f.core.root, &root, &chat).contains("(src/api/LUMEN.md) were not loaded"));
    }

    #[test]
    fn unreadable_project_notes_are_reported_and_never_lose_facts_or_run_checks() {
        let f = Fixture::new();
        let root = f.directory("project");
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"x"}}"#).unwrap();
        let files = ["index.js".to_string()];
        assert!(!crate::validation::checks(&root, &files).is_empty());
        fs::write(root.join(context::CONTEXT_FILE), [0xff, 0xfe, 0x00]).unwrap();
        assert!(notes(&f.core.root, &root, &[]).contains("were not loaded"));
        assert!(crate::validation::checks(&root, &files).is_empty());
        let mut reply = ask("<lumen-remember>Tests use vitest</lumen-remember>");
        let (_, saved, held) = crate::autonomy::gate_memory(&mut reply, &root, 0, "t");
        assert!(saved.is_empty());
        assert_eq!(held, ["Tests use vitest"]);
    }

    #[test]
    fn folder_notes_stay_inside_the_workspace() {
        let f = Fixture::new();
        let root = f.directory("project");
        let outside = f.directory("outside");
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(root.join("link"))
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        for invalid in ["link", "../outside", "/outside", ".git", "C:\\outside"] {
            assert!(directory(root.to_str().unwrap(), invalid).is_err());
        }
    }
}
