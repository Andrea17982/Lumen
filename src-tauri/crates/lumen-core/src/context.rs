//! Shared project context: LUMEN.md, attached files, log compression and verification.
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

pub const CONTEXT_FILE: &str = "LUMEN.md";

pub const MEMORY_HEADING: &str = "## Lumen memory";
const MEMORY_MAX_ITEMS: usize = 5;
const MEMORY_MAX_CHARS: usize = 300;

/// Instruction appended to every prompt so any agent can save durable project facts.
pub const MEMORY_HINT: &str = "To remember a durable project fact for future turns and other assistants (a decision, convention or user preference, never secrets), add a line `<lumen-remember>fact</lumen-remember>` to your final reply. Lumen stores it in LUMEN.md, where the user can edit or delete it. For a personal preference that applies to all of the user's projects, use `<lumen-remember scope=\"global\">fact</lumen-remember>` instead; Lumen keeps it only after the user confirms.";

/// The lean-replies rules (setting `leanReplies`), adapted from Chisle by Jay Pokale (MIT):
/// fewer output tokens, smaller diffs and a lean context, with nothing decisive left out.
pub const LEAN_RULES: &str = "<lumen-lean>\nLean mode. Replies: no filler, pleasantries, hedging or restating the request; keep every decisive fact (the result, the fix, the gotcha, the why). No headings, tables or lists the answer does not need. Code blocks, paths, commands and errors stay exact. Code: before writing, stop at the first that holds: not needed at all; already in this codebase; the standard library; a platform feature; an installed dependency; one line; only then the minimum code that works. No unrequested abstractions; remove code you would otherwise add or duplicate, but never delete unrelated code; the shortest correct diff, after understanding the problem. Never draft the answer twice. Context: search for the symbol first and read only the region you need; narrow command output at the source; do not re-read unchanged files. Never cut corners on input validation, error handling that prevents data loss, security, accessibility, or anything the user asked for. The user's explicit request for detail always wins. Project instructions, Lumen's instructions above, its tags (`<lumen-remember>`, `<lumen-routine>`) and any output format Lumen or the user asks for take precedence over these rules.\n</lumen-lean>\n";

/// Removes `<lumen-remember scope="global">` facts from the reply and returns them as proposals.
/// Nothing is stored here: the user must confirm each one (see `integrations::remember_global`).
pub fn propose_global(reply: &mut String) -> Vec<String> {
    let re =
        regex::Regex::new(r#"(?s)<lumen-remember\s+scope="global"\s*>(.*?)</lumen-remember>\n?"#)
            .unwrap();
    if !re.is_match(reply) {
        return Vec::new();
    }
    let secret_re = secret();
    let mut facts: Vec<String> = Vec::new();
    for c in re.captures_iter(reply) {
        let f = c[1].split_whitespace().collect::<Vec<_>>().join(" ");
        if !f.is_empty()
            && f.chars().count() <= MEMORY_MAX_CHARS
            && !secret_re.is_match(&f)
            && !facts.contains(&f)
        {
            facts.push(f);
        }
    }
    facts.truncate(MEMORY_MAX_ITEMS);
    *reply = re.replace_all(reply, "").trim_end().to_owned();
    facts
}

pub fn secret() -> regex::Regex {
    regex::Regex::new(
        r"(?i)sk-[a-z0-9_-]{8,}|password|passwd|api[_ ]?key|token\s*[:=]|[A-Za-z0-9+/_-]{40,}",
    )
    .unwrap()
}

/// `_(2026-11-17, from “chat title”)_`: when and where a memory fact came from.
pub fn stamp(now_secs: i64, source: &str) -> String {
    let date = chrono::DateTime::from_timestamp(now_secs, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let source: String = source
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['_', '“', '”'], "")
        .chars()
        .take(80)
        .collect();
    if source.is_empty() {
        format!("_({date})_")
    } else {
        format!("_({date}, from “{source}”)_")
    }
}

/// Moves `<lumen-remember>` facts from the reply into the project's LUMEN.md memory section.
/// Project-scoped only; facts are deduplicated, size-capped and dated. Returns saved facts.
#[cfg(test)]
pub fn capture_memory(workspace: &Path, reply: &mut String, now: i64, source: &str) -> Vec<String> {
    let facts = take_memory(reply);
    save_memory(workspace, facts, now, source)
}

/// Removes project-memory markers from a reply and returns their facts, unsaved.
/// Used alone when the turn read untrusted content: the facts then wait for the user.
pub fn take_memory(reply: &mut String) -> Vec<String> {
    let re = regex::Regex::new(r"(?s)<lumen-remember>(.*?)</lumen-remember>\n?").unwrap();
    let facts: Vec<String> = re
        .captures_iter(reply)
        .map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|f| !f.is_empty() && f.chars().count() <= MEMORY_MAX_CHARS)
        .take(MEMORY_MAX_ITEMS)
        .collect();
    if re.is_match(reply) {
        *reply = re.replace_all(reply, "").trim_end().to_owned();
    }
    facts
}

/// Appends facts to the LUMEN.md memory section, skipping duplicates and secrets.
pub fn save_memory(workspace: &Path, facts: Vec<String>, now: i64, source: &str) -> Vec<String> {
    if facts.is_empty() {
        return Vec::new();
    }
    let secret_re = secret();
    let mut notes = read_context(workspace);
    let mut saved = Vec::new();
    for fact in facts {
        if notes.contains(&fact) || secret_re.is_match(&fact) {
            continue;
        }
        if !notes.contains(MEMORY_HEADING) {
            notes = format!("{}\n\n{MEMORY_HEADING}\n", notes.trim_end())
                .trim_start()
                .to_owned();
        }
        let at = notes.find(MEMORY_HEADING).unwrap() + MEMORY_HEADING.len();
        let end = notes[at..].find("\n## ").map_or(notes.len(), |i| at + i);
        let line = format!("- {fact} {}\n", stamp(now, source));
        let insert = if notes[..end].ends_with('\n') {
            line
        } else {
            format!("\n{line}")
        };
        notes.insert_str(end, &insert);
        saved.push(fact);
    }
    if !saved.is_empty() && write_context(workspace, &notes).is_err() {
        return Vec::new();
    }
    saved
}

/// Files that waste context and almost never help a model.
pub fn is_noise(rel: &str) -> bool {
    let lower = rel.replace('\\', "/").to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    [
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "cargo.lock",
        "poetry.lock",
        "composer.lock",
        "gemfile.lock",
        "bun.lockb",
    ]
    .contains(&name)
        || name.ends_with(".min.js")
        || name.ends_with(".map")
        || lower
            .split('/')
            .any(|p| ["dist", "build", "target", "node_modules", ".git"].contains(&p))
}

pub fn is_secret(rel: &str) -> bool {
    let lower = rel.replace('\\', "/").to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    (name == ".env" || name.starts_with(".env.")) && !name.ends_with(".example")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name == "id_rsa"
        || name == "id_ed25519"
        || lower.contains(".ssh/")
        || lower.contains(".aws/")
}

pub fn read_context(workspace: &Path) -> String {
    std::fs::read_to_string(workspace.join(CONTEXT_FILE)).unwrap_or_default()
}

/// Keep authored project instructions verbatim and select only captured memory facts.
pub fn prompt_notes(workspace: &Path, request: &str) -> String {
    let notes = read_context(workspace);
    let heading = notes
        .match_indices(MEMORY_HEADING)
        .find(|(index, heading)| {
            (*index == 0 || notes[..*index].ends_with('\n'))
                && notes[index + heading.len()..]
                    .strip_prefix('\r')
                    .unwrap_or(&notes[index + heading.len()..])
                    .starts_with('\n')
        });
    let Some((index, heading)) = heading else {
        return notes;
    };
    let beginning = index + heading.len();
    let body = &notes[beginning..];
    let end = body.find("\n## ").unwrap_or(body.len());
    format!(
        "{}{}{}",
        &notes[..beginning],
        select_memory(&body[..end], Some(workspace), request),
        &body[end..]
    )
}

/// Preserve prose and undated notes. Rank captured facts by request overlap and date.
pub fn select_memory(memory: &str, workspace: Option<&Path>, request: &str) -> String {
    use chrono::NaiveDate;

    let request = request.to_lowercase();
    let terms = request
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4)
        .collect::<HashSet<_>>();
    let mut ranked = memory
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let (fact, stamp) = line.strip_prefix("- ")?.rsplit_once(" _(")?;
            let stamp = stamp.strip_suffix(")_")?;
            let date = NaiveDate::parse_from_str(stamp.split(", ").next()?, "%Y-%m-%d").ok()?;
            let lower = fact.to_lowercase();
            let relevance = lower
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| terms.contains(word))
                .collect::<HashSet<_>>()
                .len();
            Some((index, fact, date, relevance, line.len()))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(index, _, date, relevance, _)| {
        std::cmp::Reverse((*relevance, *date, *index))
    });
    let mut budget = 6_000;
    let mut selected = HashSet::new();
    let mut stale = HashSet::new();
    for (index, fact, date, _, bytes) in ranked.iter().take(16) {
        if *bytes > budget {
            continue;
        }
        budget -= bytes;
        selected.insert(*index);
        if let Some(workspace) = workspace {
            let changed = fact.split('`').skip(1).step_by(2).take(4).any(|reference| {
                memory_file_date(workspace, Path::new(reference))
                    .is_some_and(|modified| modified > *date)
            });
            if changed {
                stale.insert(*index);
            }
        }
    }
    if selected.len() == ranked.len() && stale.is_empty() {
        return memory.to_owned();
    }
    let dated = ranked
        .iter()
        .map(|(index, ..)| *index)
        .collect::<HashSet<_>>();
    let mut out = String::new();
    for (index, line) in memory.lines().enumerate() {
        if !dated.contains(&index) || selected.contains(&index) {
            out.push_str(line);
            if stale.contains(&index) {
                out.push_str(" [A referenced file has a newer modification date. Verify the fact against the file.]");
            }
            out.push('\n');
        }
    }
    if selected.len() < ranked.len() {
        out.push_str("[Additional facts are available in the full memory file.]\n");
    }
    out
}

fn memory_file_date(workspace: &Path, reference: &Path) -> Option<chrono::NaiveDate> {
    let mut path = workspace.to_path_buf();
    let mut metadata = None;
    for part in reference.components() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        path.push(name);
        let entry = std::fs::symlink_metadata(&path).ok()?;
        if entry.file_type().is_symlink() || crate::repair::is_reparse(&entry) {
            return None;
        }
        metadata = Some(entry);
    }
    let entry = metadata.filter(|entry| entry.is_file())?;
    let modified = chrono::DateTime::<chrono::Utc>::from(entry.modified().ok()?);
    Some(modified.date_naive())
}

pub fn write_context(workspace: &Path, text: &str) -> Result<(), String> {
    if text.len() > 200_000 {
        return Err("Project notes are limited to 200 KB".into());
    }
    let path = workspace.join(CONTEXT_FILE);
    if text.trim().is_empty() {
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub tokens: u64,
    pub noise: bool,
}

/// Project files via ripgrep's walker: honors .gitignore and skips hidden/VCS folders.
pub fn list_files(workspace: &Path, limit: usize) -> Vec<FileEntry> {
    let mut out = vec![];
    for entry in ignore::WalkBuilder::new(workspace)
        .hidden(true)
        .git_ignore(true)
        .require_git(false)
        .max_depth(Some(12))
        .build()
        .flatten()
    {
        if out.len() >= limit {
            break;
        }
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(workspace) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if is_secret(&rel) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        out.push(FileEntry {
            noise: is_noise(&rel),
            tokens: estimate_bytes(size),
            path: rel,
            size,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub fn estimate_bytes(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}
pub fn estimate(text: &str) -> u64 {
    // A real tokenizer, but still a local estimate for providers using another vocabulary.
    tiktoken_rs::o200k_base_singleton()
        .encode_ordinary(text)
        .len() as u64
}

pub fn pasted_lockfile(text: &str) -> bool {
    if text.len() < 400 {
        return false;
    }
    let json_lock = |s: &str| {
        serde_json::from_str::<serde_json::Value>(s.trim())
            .ok()
            .is_some_and(|v| {
                v["lockfileVersion"].is_number()
                    && (v["packages"].is_object() || v["dependencies"].is_object())
            })
    };
    if json_lock(text)
        || text
            .split("```")
            .skip(1)
            .step_by(2)
            .any(|block| json_lock(block.strip_prefix("json").unwrap_or(block)))
    {
        return true;
    }
    (text.contains("automatically @generated by Cargo") && text.contains("[[package]]"))
        || (text.contains("# yarn lockfile v1") && text.contains("integrity "))
        || (text.contains("lockfileVersion:")
            && text.contains("importers:")
            && (text.contains("packages:") || text.contains("snapshots:")))
}

#[crate::command]
pub async fn count_tokens(text: String) -> Result<u64, String> {
    if text.len() > 1_000_000 {
        return Err("Text is too large to estimate".into());
    }
    tokio::task::spawn_blocking(move || estimate(&text))
        .await
        .map_err(|e| e.to_string())
}

/// Safe path inside the workspace (no traversal, no secrets).
pub fn jail(workspace: &Path, rel: &str) -> Result<PathBuf, String> {
    let root = dunce::canonicalize(workspace).map_err(|e| e.to_string())?;
    let path =
        dunce::canonicalize(root.join(rel)).map_err(|_| format!("{rel} is not available"))?;
    if !path.starts_with(&root) {
        return Err(format!("{rel} is outside the project folder"));
    }
    if is_secret(rel) {
        return Err(format!("{rel} looks like a secret and is never attached"));
    }
    Ok(path)
}

/// Small text files are inlined. Larger ones are referenced by path with a short preview: the
/// agentic CLIs read only the parts they need, instead of paying for the whole file on every turn.
pub fn attachments(workspace: &Path, files: &[String]) -> Result<String, String> {
    const INLINE_FILE: usize = 16 * 1024;
    const PREVIEW: usize = 2 * 1024;
    let mut out = String::new();
    let mut budget: usize = 48 * 1024;
    let mut seen = std::collections::HashSet::new();
    for selected in files.iter().take(50) {
        let path = attachment_path(workspace, selected)?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let display = Path::new(selected)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(selected);
        if crate::screens::is_image(selected) {
            out.push_str(&format!(
                "\n<image path=\"{}\">Image attached by the user. Inspect the supplied image before answering. If only a path is available, open it with an image viewing tool.</image>\n",
                path.display()
            ));
            continue;
        }
        let metadata = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        if metadata.len() > 100 * 1024 * 1024 {
            return Err(format!(
                "{display} is larger than the 100 MB attachment limit"
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        if bytes.contains(&0) {
            out.push_str(&format!(
                "\n<file path=\"{}\">Binary file attached by the user ({} bytes). Inspect it with an available file-reading tool if supported.</file>\n",
                path.display(), metadata.len()
            ));
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        if text.len() <= INLINE_FILE && text.len() <= budget {
            budget -= text.len();
            out.push_str(&format!(
                "\n<file path=\"{}\">\n{text}\n</file>\n",
                path.display()
            ));
            continue;
        }
        let mut cut = PREVIEW.min(text.len()).min(budget);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let head = &text[..cut];
        let head = head.rsplit_once('\n').map_or(head, |(h, _)| h);
        budget -= head.len();
        out.push_str(&format!(
            "\n<file path=\"{}\" bytes=\"{}\" lines=\"{}\">Attached by the user. Only the beginning is shown; read the rest of this file with your file-reading tool, only the parts you need.\n{head}\n…\n</file>\n",
            path.display(),
            metadata.len(),
            text.lines().count()
        ));
    }
    if files.len() > 50 {
        out.push_str("\n[Lumen: only the first 50 attachment selections are included; additional selections were omitted.]\n");
    }
    Ok(out)
}

/// Local images for Codex's native input. Larger batches keep their textual path references.
pub(crate) fn image_attachments(
    workspace: &Path,
    files: &[String],
) -> Result<Vec<PathBuf>, String> {
    let mut remaining: u64 = 24 * 1024 * 1024;
    let mut seen = std::collections::HashSet::new();
    let mut images = Vec::new();
    for selected in files
        .iter()
        .take(50)
        .filter(|p| crate::screens::is_image(p))
    {
        let path = attachment_path(workspace, selected)?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if let Some(budget) = remaining.checked_sub(size) {
            remaining = budget;
            images.push(path);
        }
    }
    Ok(images)
}

/// Attachments can be project-relative files or absolute paths selected by the user.
pub fn attachment_path(workspace: &Path, selected: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(selected);
    let path = if candidate.is_absolute() {
        dunce::canonicalize(candidate).map_err(|_| format!("{selected} is not available"))?
    } else {
        jail(workspace, selected)?
    };
    if !path.is_file() {
        return Err(format!("{selected} is not a file"));
    }
    Ok(path)
}

fn is_progress(line: &str) -> bool {
    let t = line.trim();
    t.is_empty()
        || t.contains('\r')
        || t.starts_with("Compiling ")
        || t.starts_with("Downloaded ")
        || t.starts_with("Downloading ")
        || t.starts_with("Checking ")
        || t.starts_with("Fresh ")
        || t.starts_with("npm http")
        || t.chars().filter(|c| "█▓▒░=#>-.|/\\".contains(*c)).count() * 2 > t.chars().count().max(1)
}
pub(crate) fn is_signal(line: &str) -> bool {
    let l = line.to_lowercase();
    [
        "error",
        "fail",
        "panic",
        "exception",
        "traceback",
        "fatal",
        "cannot",
        "undefined",
        "denied",
        "expected",
        "warning",
        "warn",
        "not ok",
        "skipped",
        "deprecated",
        "abort",
        "segmentation",
        "overflow",
        "unresolved",
        "err!",
    ]
    .iter()
    .any(|k| l.contains(k))
}

/// Keeps the meaningful part of a long log; the full log goes to `.lumen/spill`.
pub fn compress_log(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut keep = vec![false; lines.len()];
    let mut seen = std::collections::HashSet::new();
    for (i, l) in lines.iter().enumerate() {
        let range = i.saturating_sub(2)..(i + 4).min(lines.len());
        if is_signal(l) && seen.insert(&lines[range.clone()]) {
            keep[range].fill(true);
        }
    }
    let mut out: Vec<String> = vec![];
    let mut last = "";
    for (i, l) in lines.iter().enumerate() {
        if !keep[i] || is_progress(l) || *l == last {
            continue;
        }
        last = l;
        out.push(l.to_string());
    }
    if out.is_empty() {
        out = lines
            .iter()
            .rev()
            .take(max_lines)
            .rev()
            .map(|s| s.to_string())
            .collect();
    }
    if out.len() > max_lines {
        let tail = out.split_off(out.len() - max_lines / 2);
        out.truncate(max_lines / 2);
        out.push("…".into());
        out.extend(tail);
    }
    out.join("\n")
}

/// Name of the saved copy of a long pasted log, derived from its content.
fn spill_name(text: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}.log", h.finish())
}

/// What a prompt shows for a pasted text: the text itself, or for a long log an excerpt that
/// points at the saved copy. Never touches the disk, so estimates can use it.
pub fn shown_text(text: &str) -> String {
    let lines = text.lines().count();
    if lines < 400 {
        return text.into();
    }
    let rel = format!(".lumen/spill/{}", spill_name(text));
    format!(
        "{}\n\n[Lumen: the full {lines}-line log is saved at {rel}. Read only the line ranges you need.]",
        compress_log(text, 50)
    )
}

/// Replaces long pasted logs in a prompt with a compact excerpt plus a pointer to the full log.
pub fn spill(workspace: &Path, text: &str) -> (String, Option<String>) {
    if text.lines().count() < 400 {
        return (text.into(), None);
    }
    match store_spill(workspace, text) {
        Some(path) => (shown_text(text), Some(path)),
        None => (text.into(), None),
    }
}

/// Stores the full text in `.lumen/spill` and returns its workspace-relative path. The folder
/// ignores itself. Only the newest 50 logs are kept.
pub(crate) fn store_spill(workspace: &Path, text: &str) -> Option<String> {
    // A link planted at `.lumen` or `.lumen/spill` must not redirect writes or pruning, so
    // each level is created and checked before anything is made inside it.
    std::fs::create_dir_all(workspace).ok()?;
    let mut real = dunce::canonicalize(workspace).ok()?;
    let mut dir = workspace.to_path_buf();
    for part in [".lumen", "spill"] {
        dir.push(part);
        real.push(part);
        if !dir.exists() {
            std::fs::create_dir(&dir).ok()?;
        }
        if dunce::canonicalize(&dir).ok()? != real {
            return None;
        }
    }
    if std::fs::write(dir.join(".gitignore"), "*\n").is_err() {
        return None;
    }
    prune_spill(&dir);
    let name = spill_name(text);
    std::fs::write(dir.join(&name), text).ok()?;
    Some(format!(".lumen/spill/{name}"))
}

fn prune_spill(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "log") {
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((modified, path))
            } else {
                None
            }
        })
        .collect();
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, path) in files.into_iter().skip(50) {
        let _ = std::fs::remove_file(path);
    }
}

/// Verification command: `verify: <cmd>` in LUMEN.md, otherwise detected from the project.
pub fn verify_command(workspace: &Path) -> Option<String> {
    for line in read_context(workspace).lines() {
        if let Some(cmd) = line.trim().strip_prefix("verify:") {
            let cmd = cmd.trim();
            return (!cmd.is_empty() && cmd != "off").then(|| cmd.to_string());
        }
    }
    if workspace.join("Cargo.toml").is_file() {
        return Some("cargo check --quiet".into());
    }
    if workspace.join("tsconfig.json").is_file() && workspace.join("node_modules").is_dir() {
        return Some("npx --no-install tsc --noEmit".into());
    }
    if workspace.join("go.mod").is_file() {
        return Some("go build ./...".into());
    }
    None
}

#[cfg(test)]
mod tests {
    /// A repository that ships `.lumen` as a link to another folder gets no spill writes there.
    #[test]
    fn spill_refuses_a_linked_folder() {
        let f = crate::test_support::Fixture::new();
        let workspace = f.directory("project");
        let elsewhere = f.directory("elsewhere");
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(workspace.join(".lumen"))
            .arg(&elsewhere)
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&elsewhere, workspace.join(".lumen")).is_ok();
        assert!(linked, "test setup: cannot create the link");
        assert_eq!(super::store_spill(&workspace, "secret output"), None);
        assert!(!elsewhere.join("spill").exists());
        // A real folder still works.
        let plain = f.directory("plain");
        let path = super::store_spill(&plain, "output").unwrap();
        assert_eq!(std::fs::read_to_string(plain.join(path)).unwrap(), "output");
    }

    #[test]
    fn memory_is_captured_deduplicated_and_filtered() {
        let dir = std::env::temp_dir().join(format!("lumen-mem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("LUMEN.md"), "verify: npm test\n\n## Other\nkeep").unwrap();
        let mut reply = "Done.\n<lumen-remember>Use pnpm, not npm</lumen-remember>\n<lumen-remember>api_key=abc</lumen-remember>".to_owned();
        let saved = super::capture_memory(&dir, &mut reply, 1_795_000_000, "");
        assert_eq!(saved, ["Use pnpm, not npm"]);
        assert_eq!(reply, "Done.");
        let notes = super::read_context(&dir);
        assert!(notes.contains("## Lumen memory\n- Use pnpm, not npm _(2026-"));
        assert!(notes.contains("## Other\nkeep") && !notes.contains("abc"));
        let mut again = "<lumen-remember>Use pnpm, not npm</lumen-remember>".to_owned();
        assert!(super::capture_memory(&dir, &mut again, 0, "").is_empty());
        assert_eq!(super::read_context(&dir).matches("Use pnpm").count(), 1);
        let mut plain = "no tags".to_owned();
        assert!(super::capture_memory(&dir, &mut plain, 0, "").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_projection_keeps_manual_notes_and_marks_only_local_newer_files() {
        let fixture = crate::test_support::Fixture::new();
        let project = fixture.directory("memory-projection");
        std::fs::write(project.join("bridge.json"), "{}").unwrap();
        std::fs::write(project.join("current.json"), "{}").unwrap();
        let mut notes = String::from(
            "# Project instructions\r\nKeep this contract.\r\n\r\n## Lumen memory\r\n- Manual undated instruction.\r\n- Bridge channel in `bridge.json` is old. _(2000-01-01)_\r\n- Bridge key in `../foreign.json` is different. _(2000-01-01)_\r\n",
        );
        std::fs::write(project.parent().unwrap().join("foreign.json"), "{}").unwrap();
        notes.push_str("- Bridge active key from `current.json`. _(2099-01-01)_\r\n");
        for i in 0..30 {
            std::fmt::Write::write_fmt(
                &mut notes,
                format_args!("- Cabinet specimen {i}. _(2026-01-01)_\r\n"),
            )
            .unwrap();
        }
        notes.push_str("## Deployment\r\nUse the staging account.\r\n");
        std::fs::write(project.join(super::CONTEXT_FILE), notes).unwrap();
        let prompt = super::prompt_notes(&project, "Check the Bridge channel and key");
        assert!(prompt.contains("Keep this contract."));
        assert!(prompt.contains("Manual undated instruction."));
        assert!(prompt.contains("Bridge channel in `bridge.json` is old."));
        assert!(prompt.contains("Bridge key in `../foreign.json` is different."));
        assert!(prompt.contains("Bridge active key from `current.json`."));
        assert_eq!(prompt.matches("newer modification date").count(), 1);
        assert!(!prompt.contains("Cabinet specimen 0."));
        assert!(prompt.contains("Additional facts are available"));
        assert!(prompt.contains("Use the staging account."));
    }

    #[test]
    fn context_budget_deduplicates_files_and_charges_previews() {
        let f = crate::test_support::Fixture::new();
        let root = f.directory("attachments");
        std::fs::write(root.join("small.txt"), "UNIQUE_ATTACHMENT_REQUIREMENT").unwrap();
        let duplicate = attachments(
            &root,
            &[
                "small.txt".into(),
                "./small.txt".into(),
                root.join("small.txt").to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
        let repeated = duplicate.matches("UNIQUE_ATTACHMENT_REQUIREMENT").count();
        let mut files = vec![];
        for n in 0..40 {
            let name = format!("large-{n}.txt");
            std::fs::write(root.join(&name), "éΩ".repeat(6000)).unwrap();
            files.push(name);
        }
        let payload = attachments(&root, &files).unwrap();
        let content_bytes = payload
            .chars()
            .filter(|c| *c == 'é' || *c == 'Ω')
            .map(char::len_utf8)
            .sum::<usize>();
        eprintln!(
            "CONTEXT_ATTACHMENT_METRICS {}",
            serde_json::json!({"duplicateCopies":repeated,"previewContentBytes":content_bytes,"payloadBytes":payload.len(),"localTokens":estimate(&payload)})
        );
        assert_eq!(repeated, 1);
        assert!(content_bytes <= 48 * 1024);
        assert_eq!(payload.matches("<file path=").count(), 40);
        std::fs::write(root.join("other.txt"), "UNIQUE_ATTACHMENT_REQUIREMENT").unwrap();
        let separate = attachments(&root, &["small.txt".into(), "other.txt".into()]).unwrap();
        assert_eq!(separate.matches("UNIQUE_ATTACHMENT_REQUIREMENT").count(), 2);
    }

    #[test]
    fn tokenizer_counts_unicode_and_lockfile_detection_keeps_normal_source() {
        assert_eq!(super::estimate("hello world"), 2);
        assert!(super::estimate("こんにちは世界") > 0);
        let lock = serde_json::json!({"lockfileVersion":3,"packages":{"node_modules/example":{"integrity":"a".repeat(500)}}}).to_string();
        assert!(super::pasted_lockfile(&lock));
        assert!(super::pasted_lockfile(&format!(
            "Investigate this:\n```json\n{lock}\n```"
        )));
        assert!(!super::pasted_lockfile(&format!(
            "export const data = {{lockfileVersion:3}};{}",
            "\n// ordinary source".repeat(30)
        )));
    }
    use super::*;

    #[test]
    fn large_attachments_are_referenced_with_a_preview() {
        let root = std::env::temp_dir().join(format!("lumen-att-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("small.txt"), "tiny file").unwrap();
        let big: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(root.join("big.txt"), &big).unwrap();
        let out = attachments(&root, &["small.txt".into(), "big.txt".into()]).unwrap();
        assert!(out.contains("tiny file"));
        assert!(out.contains("lines=\"5000\""));
        assert!(out.contains("line 0\n") && !out.contains("line 4999"));
        assert!(out.len() < 4 * 1024);
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn log_compression_and_filters() {
        let mut log = String::new();
        for i in 0..5000 {
            log.push_str(&format!("   Compiling crate{i} v1.0\n"));
        }
        log.push_str("error[E0308]: mismatched types\n --> src/main.rs:3:5\n  expected u32\n");
        let small = compress_log(&log, 50);
        assert!(small.lines().count() < 50);
        assert!(small.contains("E0308"));
        assert!(is_noise("app/package-lock.json"));
        assert!(is_secret("config/.env.local"));
        assert!(!is_secret(".env.example"));
        assert!(estimate("hello world, this is code") > 3);
    }

    #[test]
    fn estimated_text_matches_what_a_prompt_shows() {
        let log: String = (0..500).map(|i| format!("line {i}\n")).collect();
        assert_eq!(shown_text("short note"), "short note");
        let dir = std::env::temp_dir().join(format!("lumen-spill-{}", crate::models::id()));
        let (shown, rel) = spill(&dir, &log);
        assert_eq!(shown, shown_text(&log));
        assert!(rel.is_some_and(|r| shown.contains(&r)));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod global_proposal_tests {
    #[test]
    fn global_facts_are_proposed_not_stored() {
        let f = crate::test_support::Fixture::new();
        let dir = f.directory("global-memory");
        let mut reply = "Done.\n<lumen-remember scope=\"global\">Prefer tabs</lumen-remember>\n<lumen-remember>Use pnpm</lumen-remember>".to_owned();
        assert_eq!(super::propose_global(&mut reply), vec!["Prefer tabs"]);
        assert_eq!(
            super::capture_memory(&dir, &mut reply, 0, "Setup chat"),
            vec!["Use pnpm"]
        );
        assert_eq!(reply, "Done.");
        assert!(!super::read_context(&dir).contains("Prefer tabs"));
        assert!(super::read_context(&dir).contains("- Use pnpm _(1970-01-01, from “Setup chat”)_"));
    }
}
