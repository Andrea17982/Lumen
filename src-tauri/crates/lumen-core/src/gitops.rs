//! Invisible git plumbing: checkpoints and isolated worktrees never touch the
//! user's index, HEAD or visible branches (except the explicit lane branches).
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use tokio::process::Command;

/// Repository settings that would run a program on a git call nobody approved: fsmonitor,
/// a pager and hooks (a repository may point `core.hooksPath` into its own, agent-writable
/// tree). Environment config outranks every config file. System and global files stay:
/// they hold the user's credential helper and safe.directory entries, and the repository
/// cannot write them. Filter drivers stay too: Git LFS defines its own there.
pub(crate) fn guarded_config() -> [(&'static str, &'static str); 7] {
    [
        ("GIT_CONFIG_COUNT", "3"),
        ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
        ("GIT_CONFIG_VALUE_0", "false"),
        ("GIT_CONFIG_KEY_1", "core.pager"),
        ("GIT_CONFIG_VALUE_1", "cat"),
        ("GIT_CONFIG_KEY_2", "core.hooksPath"),
        (
            "GIT_CONFIG_VALUE_2",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        ),
    ]
}

pub(crate) fn git_cmd(dir: &Path) -> Command {
    let mut c = crate::proc::command("git");
    c.current_dir(dir)
        .envs(guarded_config())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Lumen")
        .env("GIT_AUTHOR_EMAIL", "lumen@localhost")
        .env("GIT_COMMITTER_NAME", "Lumen")
        .env("GIT_COMMITTER_EMAIL", "lumen@localhost")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    c
}

pub(crate) async fn run(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String, String> {
    run_io(dir, args, index, None)
        .await
        .map(|o| String::from_utf8_lossy(&o).into_owned())
}

/// Raw git call; `input` is written to stdin. Private-index calls never convert line endings.
async fn run_io(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    use tokio::io::AsyncWriteExt;
    let mut c = git_cmd(dir);
    if let Some(i) = index {
        // Private-index plumbing is byte-exact: no CRLF conversion in snapshots or restores.
        c.args(["-c", "core.autocrlf=false", "-c", "core.safecrlf=false"]);
        c.env("GIT_INDEX_FILE", i);
    }
    c.args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if input.is_some() {
        c.stdin(std::process::Stdio::piped());
    }
    let run = async {
        let mut child = c
            .spawn()
            .map_err(|e| format!("git is not available: {e}"))?;
        if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
            // Written concurrently with reading, so large inputs cannot deadlock on full pipes.
            tokio::spawn(async move {
                let _ = stdin.write_all(&bytes).await;
            });
        }
        child.wait_with_output().await.map_err(|e| e.to_string())
    };
    let out = tokio::time::timeout(std::time::Duration::from_secs(120), run)
        .await
        .map_err(|_| "git timed out")??;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

/// Paths whose bytes git would transform on add or checkout (`text`, `eol`, `filter`,
/// `ident`, `working-tree-encoding` attributes), and the filter drivers they name.
async fn attributed(top: &Path, paths: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    if paths.is_empty() {
        return Ok((vec![], vec![]));
    }
    let out = run_io(
        top,
        &[
            "check-attr",
            "-z",
            "--stdin",
            "text",
            "eol",
            "filter",
            "ident",
            "working-tree-encoding",
        ],
        None,
        Some(paths.join("\0").into_bytes()),
    )
    .await?;
    let out = String::from_utf8_lossy(&out);
    let fields: Vec<&str> = out.split('\0').collect();
    let (mut hit, mut filters) = (BTreeSet::new(), BTreeSet::new());
    for row in fields.as_chunks::<3>().0 {
        let (path, attr, value) = (row[0], row[1], row[2]);
        if value == "unspecified" || value == "unset" {
            continue;
        }
        hit.insert(path.to_string());
        if attr == "filter" {
            filters.insert(value.to_string());
        }
    }
    Ok((hit.into_iter().collect(), filters.into_iter().collect()))
}

/// Config that turns named filter drivers into byte-exact no-ops, so neither a snapshot
/// nor a restore runs an external clean/smudge process (for example a Git LFS download).
fn neutral(filters: &[String]) -> Vec<String> {
    filters
        .iter()
        .filter(|f| {
            f.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
        .flat_map(|f| {
            [
                format!("filter.{f}.clean=cat"),
                format!("filter.{f}.smudge=cat"),
                format!("filter.{f}.process="),
                format!("filter.{f}.required=false"),
            ]
        })
        .flat_map(|kv| ["-c".to_string(), kv])
        .collect()
}

fn argv(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

async fn all_paths(top: &Path) -> Result<Vec<String>, String> {
    Ok(run(
        top,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        None,
    )
    .await?
    .split('\0')
    .filter(|p| !p.is_empty())
    .map(String::from)
    .collect())
}

/// Uncommitted paths (tracked changes and untracked files) with their two-letter status.
pub async fn changed_paths(top: &Path) -> Result<Vec<(String, String)>, String> {
    let out = run(
        top,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        None,
    )
    .await?;
    let mut items = vec![];
    let mut parts = out.split('\0').filter(|p| !p.is_empty());
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let (status, path) = entry.split_at(3);
        // Renames list the new path first, then the old one.
        if status.starts_with('R') || status.starts_with('C') {
            parts.next();
        }
        items.push((status.trim().to_string(), path.to_string()));
    }
    Ok(items)
}

/// `git init` in a folder so Orchestra can use worktrees there.
pub async fn init(dir: &Path) -> Result<(), String> {
    run(dir, &["init", "-q"], None).await.map(|_| ())
}

/// Repository root for a workspace folder, if it is inside a git work tree.
pub async fn toplevel(dir: &Path) -> Option<PathBuf> {
    run(dir, &["rev-parse", "--show-toplevel"], None)
        .await
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .and_then(|p| dunce::canonicalize(p).ok())
}

fn temp_index(top: &Path) -> PathBuf {
    std::env::temp_dir().join(format!(
        "lumen-index-{}-{}",
        top.to_string_lossy().len(),
        crate::models::id()
    ))
}

/// Writes the current working tree (tracked + untracked, honoring .gitignore)
/// to a tree object through a private index.
pub async fn write_tree(top: &Path) -> Result<String, String> {
    let index = temp_index(top);
    let result = async {
        let (exact, filters) = attributed(top, &all_paths(top).await?).await?;
        // Seeding from HEAD keeps `add -A` fast on large repositories.
        let _ = run(top, &["read-tree", "HEAD"], Some(&index)).await;
        let mut add = neutral(&filters);
        add.extend(["add", "-A", "--", "."].map(String::from));
        run(top, &argv(&add), Some(&index)).await?;
        // Attributed files are stored exactly as they are on disk, not as git would normalize them.
        let present: Vec<&String> = exact.iter().filter(|p| top.join(p).is_file()).collect();
        if !present.is_empty() {
            let list: String = present.iter().map(|p| format!("{p}\n")).collect();
            let hashes = run_io(
                top,
                &["hash-object", "-w", "--no-filters", "--stdin-paths"],
                None,
                Some(list.into_bytes()),
            )
            .await?;
            let hashes = String::from_utf8_lossy(&hashes);
            let staged = run(top, &["ls-files", "-s", "-z"], Some(&index)).await?;
            let modes: std::collections::HashMap<&str, &str> = staged
                .split('\0')
                .filter_map(|r| {
                    let (meta, path) = r.split_once('\t')?;
                    Some((path, meta.split(' ').next()?))
                })
                .collect();
            let info: String = present
                .iter()
                .zip(hashes.lines())
                .map(|(p, h)| {
                    let mode = modes.get(p.as_str()).copied().unwrap_or("100644");
                    format!("{mode} {h}\t{p}\0")
                })
                .collect();
            run_io(
                top,
                &["update-index", "-z", "--index-info"],
                Some(&index),
                Some(info.into_bytes()),
            )
            .await?;
        }
        Ok::<_, String>(
            run(top, &["write-tree"], Some(&index))
                .await?
                .trim()
                .to_string(),
        )
    }
    .await;
    let _ = std::fs::remove_file(&index);
    result
}

/// Snapshot kept alive against `git gc` through a private ref.
pub async fn checkpoint(top: &Path, key: &str) -> Result<String, String> {
    let snapshot = async || {
        let tree = write_tree(top).await?;
        let commit = run(top, &["commit-tree", &tree, "-m", "Lumen checkpoint"], None).await?;
        Ok::<_, String>((tree, commit))
    };
    let mut result = snapshot().await;
    // Concurrent Git for Windows writers can briefly contend on the same loose object.
    if cfg!(windows) {
        for delay in [25, 75, 150] {
            if !result.as_ref().is_err_and(|e| {
                e.contains("unable to write file")
                    && e.contains("/objects/")
                    && e.contains("Permission denied")
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            result = snapshot().await;
        }
    }
    let (tree, commit) = result?;
    run(
        top,
        &[
            "update-ref",
            &format!("refs/lumen/checkpoints/{key}"),
            commit.trim(),
        ],
        None,
    )
    .await?;
    Ok(tree)
}

/// Files that a restore would change, as `M path`, `A path` (recreated) or `D path` (removed).
pub async fn preview(top: &Path, tree: &str) -> Result<Vec<String>, String> {
    let now = write_tree(top).await?;
    let out = run(
        top,
        &[
            "diff-tree",
            "-r",
            "--name-status",
            "--no-renames",
            &now,
            tree,
        ],
        None,
    )
    .await?;
    Ok(out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.replace('\t', " "))
        .collect())
}

/// Restores the working tree to a snapshot without changing the user's index or HEAD.
pub async fn restore(top: &Path, tree: &str) -> Result<usize, String> {
    // As in Hermes Agent's rollback, the state being replaced is kept first, so a restore
    // can itself be undone from `refs/lumen/checkpoints/before-restore-*`.
    let current_tree = checkpoint(top, &format!("before-restore-{}", crate::models::id())).await?;
    checkout_changes(top, &current_tree, tree).await
}

async fn checkout_changes(top: &Path, current_tree: &str, tree: &str) -> Result<usize, String> {
    // Only the paths that differ are touched: rewriting every file made a restore of a
    // 50,000-file checkout take minutes (T3 Code's checkpoint timeouts).
    let diff = run_io(
        top,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--name-status",
            "--no-renames",
            current_tree,
            tree,
        ],
        None,
        None,
    )
    .await?;
    let diff =
        String::from_utf8(diff).map_err(|_| "Git reported a path that is not valid UTF-8")?;
    let mut fields = diff.split('\0').filter(|s| !s.is_empty());
    let (mut removed, mut paths) = (vec![], vec![]);
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if status == "D" {
            removed.push(path.to_owned());
        } else {
            paths.push(path.to_owned());
        }
    }
    let changed = removed.len() + paths.len();
    let (mut exact, filters) = attributed(top, &paths).await?;
    for extra in &removed {
        let path = top.join(extra);
        if let Err(error) = std::fs::remove_file(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("Cannot remove {}: {error}", path.display()));
            }
        }
    }
    let index = temp_index(top);
    let result = async {
        if paths.is_empty() {
            return Ok(());
        }
        run(top, &["read-tree", tree], Some(&index)).await?;
        let mut checkout = neutral(&filters);
        checkout.extend(["checkout-index", "-f", "-z", "--stdin"].map(String::from));
        let list: String = paths.iter().map(|p| format!("{p}\0")).collect();
        run_io(top, &argv(&checkout), Some(&index), Some(list.into_bytes())).await?;
        // Attributes as of the snapshot, now that its own .gitattributes is back on disk.
        exact.extend(attributed(top, &paths).await?.0);
        exact.sort_unstable();
        exact.dedup();
        // Snapshot bytes of attributed files were stored unconverted: write them back as-is.
        for path in exact {
            let destination = top.join(&path);
            if std::fs::symlink_metadata(&destination)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                continue;
            }
            let spec = format!("{tree}:{path}");
            let blob = run_io(top, &["cat-file", "blob", &spec], None, None).await?;
            std::fs::write(destination, blob).map_err(|e| format!("Cannot restore {path}: {e}"))?;
        }
        Ok::<_, String>(())
    }
    .await;
    let _ = std::fs::remove_file(&index);
    result.map(|_| changed)
}

/// Unified diff (-U3) between a snapshot and the current working tree.
pub async fn diff_since(top: &Path, tree: &str, limit: usize) -> Result<String, String> {
    let now = write_tree(top).await?;
    let diff = run(
        top,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-U3",
            "--no-color",
            tree,
            &now,
        ],
        None,
    )
    .await?;
    Ok(truncate(diff, limit))
}

/// Exact paths changed by this turn, including new files, relative to its checkpoint.
pub async fn paths_since(top: &Path, tree: &str) -> Result<Vec<String>, String> {
    let current = write_tree(top).await?;
    let changed = run(
        top,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "-z",
            tree,
            &current,
        ],
        None,
    )
    .await?;
    Ok(changed
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}

/// Summary of uncommitted work relative to HEAD, for compact handoffs.
pub async fn diff_head(top: &Path, limit: usize) -> Result<String, String> {
    let stat = run(
        top,
        &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
        None,
    )
    .await
    .unwrap_or_default();
    let new = run(top, &["ls-files", "--others", "--exclude-standard"], None)
        .await
        .unwrap_or_default();
    let new = if new.trim().is_empty() {
        String::new()
    } else {
        format!("New files:\n{new}")
    };
    let diff = run(
        top,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-U3",
            "--no-color",
            "HEAD",
        ],
        None,
    )
    .await
    .unwrap_or_default();
    Ok(truncate(format!("{stat}{new}\n{diff}"), limit))
}

pub fn truncate(mut s: String, limit: usize) -> String {
    if s.len() > limit {
        let mut cut = limit;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n… (diff truncated)");
    }
    s
}

/// A worktree on its own branch started at commit `at`, seeded with the tree `base` (the
/// user's uncommitted state when `at` is HEAD).
pub async fn add_lane(
    top: &Path,
    base: &str,
    path: &Path,
    branch: &str,
    at: &str,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let p = path.to_string_lossy();
    if run(top, &["rev-parse", "--verify", at], None).await.is_ok() {
        run(top, &["worktree", "add", "-b", branch, &p, at], None).await?;
    } else {
        run(
            top,
            &["worktree", "add", "--orphan", "-b", branch, &p],
            None,
        )
        .await?;
    }
    // Byte-exact checkout: with core.autocrlf the lane would get CRLF files and its
    // patch would rewrite every line, so it could no longer apply to the user's folder.
    run(
        path,
        &[
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.safecrlf=false",
            "read-tree",
            "-u",
            "--reset",
            base,
        ],
        None,
    )
    .await?;
    Ok(())
}

pub async fn lane_patch(path: &Path, base: &str) -> Result<String, String> {
    let now = write_tree(path).await?;
    run(
        path,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--no-color",
            base,
            &now,
        ],
        None,
    )
    .await
}

pub(crate) async fn task_patch(path: &Path, base: &str, tree: &str) -> Result<Vec<u8>, String> {
    run_io(
        path,
        &[
            "diff",
            "--binary",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            base,
            tree,
        ],
        None,
        None,
    )
    .await
}

pub async fn apply_patch(top: &Path, patch: &str) -> Result<(), String> {
    if patch.trim().is_empty() {
        return Err("This version has no file changes".into());
    }
    let file = std::env::temp_dir().join(format!("lumen-{}.patch", crate::models::id()));
    std::fs::write(&file, patch).map_err(|e| e.to_string())?;
    let f = file.to_string_lossy().to_string();
    let result = match run(top, &["apply", "--check", &f], None).await {
        Ok(_) => run(top, &["apply", "--whitespace=nowarn", &f], None).await.map(|_| ()),
        Err(e) => Err(format!(
            "The project changed since this version was produced, so it cannot be applied cleanly: {e}"
        )),
    };
    let _ = std::fs::remove_file(file);
    result
}

pub(crate) async fn apply_task_tree(
    top: &Path,
    before: &str,
    after: &str,
    patch: &[u8],
) -> Result<(), String> {
    // Git detects incompatible files. The raw checkout preserves bytes even under attributes.
    run_io(
        top,
        &["-c", "core.autocrlf=false", "apply", "--check", "-"],
        None,
        Some(patch.to_vec()),
    )
    .await
    .map_err(|e| format!("The project changed since this version was produced, so it cannot be applied cleanly: {e}"))?;
    if write_tree(top).await? != before {
        return Err("The project changed while Lumen was preparing Apply. The task folder is kept for review.".into());
    }
    checkout_changes(top, before, after).await.map(|_| ())
}

/// Apply to a private index to predict the resulting project tree without touching its files.
pub(crate) async fn patched_tree(top: &Path, before: &str, patch: &[u8]) -> Result<String, String> {
    let index = temp_index(top);
    let result = async {
        run(top, &["read-tree", before], Some(&index)).await?;
        run_io(
            top,
            &["apply", "--cached", "--whitespace=nowarn", "-"],
            Some(&index),
            Some(patch.to_vec()),
        )
        .await?;
        run(top, &["write-tree"], Some(&index))
            .await
            .map(|tree| tree.trim().to_string())
    }
    .await;
    let _ = std::fs::remove_file(index);
    result
}

pub async fn remove_lane(top: &Path, path: &Path, branch: &str) {
    remove_worktree(top, path).await;
    let _ = run(top, &["branch", "-D", branch], None).await;
    let _ = run(top, &["worktree", "prune"], None).await;
}

/// Applied worktrees may still contain ignored files. Keep those for explicit recovery.
pub(crate) async fn clean_applied_lane(top: &Path, path: &Path, branch: &str) {
    if ignored_paths(path).await != Ok(0) {
        return;
    }
    if let Err(error) = run(top, &["worktree", "remove", &path.to_string_lossy()], None).await {
        eprintln!(
            "Could not clean up applied worktree {}: {error}",
            path.display()
        );
    } else if let Err(error) = run(top, &["branch", "-D", branch], None).await {
        eprintln!("Could not remove applied task branch {branch}: {error}");
    }
}

pub(crate) async fn ignored_paths(path: &Path) -> Result<usize, String> {
    run(
        path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
        None,
    )
    .await
    .map(|paths| paths.split_terminator('\0').count())
}

/// Removes a worktree folder and keeps its branch.
pub async fn remove_worktree(top: &Path, path: &Path) {
    let _ = run(
        top,
        &["worktree", "remove", "--force", &path.to_string_lossy()],
        None,
    )
    .await;
    if path.exists() {
        let _ = std::fs::remove_dir_all(path);
    }
    let _ = run(top, &["worktree", "prune"], None).await;
}

/// Signing runs a program (`gpg.program`, `gpg.ssh.program`, an SSH key command). Lumen's
/// commits sign only when the user's global or system configuration asks for it, with the
/// programs named there: the repository's own configuration, which an agent may have
/// written, can neither turn signing on nor choose what runs. Returns `-c` arguments.
async fn trusted_signing(dir: &Path) -> Vec<String> {
    // No match exits with status 1, and an unreadable list falls back to no signing.
    let listed = run(
        dir,
        &[
            "config",
            "--show-scope",
            "--get-regexp",
            r"^(commit\.gpgsign|gpg\.)",
        ],
        None,
    )
    .await
    .unwrap_or_default();
    let mut trusted = std::collections::HashMap::new();
    for line in listed.lines() {
        let Some((scope, entry)) = line.split_once('\t') else {
            continue;
        };
        if !matches!(scope, "global" | "system") {
            continue;
        }
        let (key, value) = entry.split_once(' ').unwrap_or((entry, ""));
        trusted.insert(key.to_ascii_lowercase(), value.to_string());
    }
    let get = |key: &str| trusted.get(key).cloned();
    let openpgp = get("gpg.openpgp.program")
        .or_else(|| get("gpg.program"))
        .unwrap_or_else(|| "gpg".into());
    [
        (
            "commit.gpgSign",
            get("commit.gpgsign").unwrap_or_else(|| "false".into()),
        ),
        (
            "gpg.format",
            get("gpg.format").unwrap_or_else(|| "openpgp".into()),
        ),
        ("gpg.program", openpgp.clone()),
        ("gpg.openpgp.program", openpgp),
        (
            "gpg.x509.program",
            get("gpg.x509.program").unwrap_or_else(|| "gpgsm".into()),
        ),
        (
            "gpg.ssh.program",
            get("gpg.ssh.program").unwrap_or_else(|| "ssh-keygen".into()),
        ),
        // Empty runs nothing: without a trusted key command, signing without a key fails.
        (
            "gpg.ssh.defaultKeyCommand",
            get("gpg.ssh.defaultkeycommand").unwrap_or_default(),
        ),
    ]
    .into_iter()
    .flat_map(|(key, value)| ["-c".to_string(), format!("{key}={value}")])
    .collect()
}

/// Commits everything in `dir` with the user's git identity (Lumen's when none is set).
/// Returns the new commit hash, or None when there is nothing to commit.
pub async fn commit_all(dir: &Path, message: &str) -> Result<Option<String>, String> {
    if changed_paths(dir).await?.is_empty() {
        return Ok(None);
    }
    let identity = run(dir, &["config", "user.email"], None)
        .await
        .is_ok_and(|e| !e.trim().is_empty());
    let mut c = crate::proc::command("git");
    c.current_dir(dir)
        .envs(guarded_config())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if !identity {
        c.args(["-c", "user.name=Lumen", "-c", "user.email=lumen@localhost"]);
    }
    c.args(trusted_signing(dir).await);
    run(dir, &["add", "-A"], None).await?;
    let file = std::env::temp_dir().join(format!("lumen-commit-{}.txt", crate::models::id()));
    std::fs::write(&file, message).map_err(|e| e.to_string())?;
    let out = c
        .args(["commit", "-q", "--no-verify", "-F"])
        .arg(&file)
        .output()
        .await;
    let _ = std::fs::remove_file(&file);
    let out = out.map_err(|e| format!("git is not available: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(Some(
        run(dir, &["rev-parse", "HEAD"], None)
            .await?
            .trim()
            .to_string(),
    ))
}

/// The remote's default branch (`origin/HEAD`), else the current branch, else `main`.
pub async fn default_base(top: &Path) -> String {
    if let Ok(r) = run(
        top,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        None,
    )
    .await
    {
        if let Some(b) = r.trim().strip_prefix("origin/") {
            return b.to_string();
        }
    }
    match run(top, &["branch", "--show-current"], None).await {
        Ok(b) if !b.trim().is_empty() => b.trim().to_string(),
        _ => "main".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn setup() -> Option<PathBuf> {
        let dir = std::env::temp_dir().join(format!("lumen-git-{}", crate::models::id()));
        std::fs::create_dir_all(&dir).ok()?;
        run(&dir, &["init", "-q"], None).await.ok()?;
        std::fs::write(dir.join("a.txt"), "one").ok()?;
        run(&dir, &["add", "."], None).await.ok()?;
        run(
            &dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "init",
            ],
            None,
        )
        .await
        .ok()?;
        dunce::canonicalize(dir).ok()
    }
    #[tokio::test]
    async fn checkpoint_restore_and_lanes() {
        let Some(top) = setup().await else { return };
        std::fs::write(top.join("a.txt"), "dirty").unwrap();
        let tree = checkpoint(&top, "t1").await.unwrap();
        std::fs::write(top.join("a.txt"), "changed").unwrap();
        std::fs::write(top.join("new.txt"), "x").unwrap();
        assert_eq!(preview(&top, &tree).await.unwrap().len(), 2);
        restore(&top, &tree).await.unwrap();
        assert_eq!(std::fs::read_to_string(top.join("a.txt")).unwrap(), "dirty");
        assert!(!top.join("new.txt").exists());
        // The user's own index is untouched: a.txt stays unstaged.
        let status = run(&top, &["status", "--porcelain"], None).await.unwrap();
        assert!(status.contains(" M a.txt"));
        let lane = top.parent().unwrap().join(format!(
            "{}-lane",
            top.file_name().unwrap().to_string_lossy()
        ));
        add_lane(&top, &tree, &lane, "lumen/test-lane", "HEAD")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(lane.join("a.txt")).unwrap(),
            "dirty"
        );
        std::fs::write(lane.join("a.txt"), "from lane").unwrap();
        let patch = lane_patch(&lane, &tree).await.unwrap();
        apply_patch(&top, &patch).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(top.join("a.txt")).unwrap(),
            "from lane"
        );
        remove_lane(&top, &lane, "lumen/test-lane").await;
        assert!(!lane.exists());
        let _ = std::fs::remove_dir_all(top);
    }

    fn bytes(top: &Path, p: &str) -> Vec<u8> {
        std::fs::read(top.join(p)).unwrap()
    }

    #[tokio::test]
    async fn task_apply_preserves_bytes_under_checkout_attributes() {
        let Some(top) = setup().await else { return };
        std::fs::write(top.join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
        let before = write_tree(&top).await.unwrap();
        std::fs::write(top.join("legacy.txt"), b"caf\xe8\n").unwrap();
        let tree = write_tree(&top).await.unwrap();
        let patch = task_patch(&top, &before, &tree).await.unwrap();
        std::fs::remove_file(top.join("legacy.txt")).unwrap();
        let after = patched_tree(&top, &before, &patch).await.unwrap();
        apply_task_tree(&top, &before, &after, &patch)
            .await
            .unwrap();
        assert_eq!(bytes(&top, "legacy.txt"), b"caf\xe8\n");
        assert_eq!(write_tree(&top).await.unwrap(), after);
        let _ = std::fs::remove_dir_all(top);
    }

    /// Scale probe for T3 Code's checkpoint timeouts: checkpoint, preview and restore on a
    /// large repository. Synthetic by default; LUMEN_BENCH_REPO clones a real one with
    /// --local into TEMP, so the original is never touched. Prints one JSON line.
    #[tokio::test]
    #[ignore = "timing probe on a large repository; run on demand"]
    async fn rewind_scale_probe() {
        use std::time::Instant;
        let top = std::env::temp_dir().join(format!("lumen-scale-{}", crate::models::id()));
        let files: usize = std::env::var("LUMEN_BENCH_FILES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(50_000);
        let source = std::env::var("LUMEN_BENCH_REPO").ok();
        let started = Instant::now();
        if let Some(repo) = &source {
            run(
                Path::new(repo),
                &["clone", "-q", "--local", repo, &top.to_string_lossy()],
                None,
            )
            .await
            .unwrap();
        } else {
            std::fs::create_dir_all(&top).unwrap();
            for i in 0..files {
                let dir = top.join(format!("src/m{:03}", i % 500));
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(
                    dir.join(format!("f{i}.ts")),
                    format!("export const v{i} = {i};\n").repeat(20),
                )
                .unwrap();
            }
            // Setup is not measured and may exceed run()'s per-command timeout.
            for args in [
                &["init", "-q"][..],
                &["add", "."],
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-qm",
                    "init",
                ],
            ] {
                assert!(std::process::Command::new("git")
                    .args(args)
                    .current_dir(&top)
                    .status()
                    .unwrap()
                    .success());
            }
        }
        let tracked = run(&top, &["ls-files"], None)
            .await
            .unwrap()
            .lines()
            .count();
        let setup_ms = started.elapsed().as_millis();
        // A turn's worth of work: 1% edited, 2,000 new untracked files.
        let paths: Vec<String> = run(&top, &["ls-files"], None)
            .await
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        let timed = |t: Instant| t.elapsed().as_millis();
        let t = Instant::now();
        let tree = checkpoint(&top, "scale").await.unwrap();
        let checkpoint_ms = timed(t);
        for p in paths.iter().step_by(100) {
            let _ = std::fs::write(top.join(p), "edited by the agent\n");
        }
        std::fs::create_dir_all(top.join("generated")).unwrap();
        for i in 0..2000 {
            std::fs::write(top.join(format!("generated/n{i}.txt")), "new").unwrap();
        }
        let t = Instant::now();
        let changes = preview(&top, &tree).await.unwrap().len();
        let preview_ms = timed(t);
        let t = Instant::now();
        restore(&top, &tree).await.unwrap();
        let restore_ms = timed(t);
        let exact = write_tree(&top).await.unwrap() == tree;
        let line = serde_json::json!({"probe":"rewind-scale","source":source.as_deref().unwrap_or("synthetic"),
            "trackedFiles":tracked,"changes":changes,"setupMs":setup_ms,"checkpointMs":checkpoint_ms,
            "previewMs":preview_ms,"restoreMs":restore_ms,"exact":exact});
        println!("{line}");
        if let Some(path) = std::env::var_os("LUMEN_BENCH_OUTPUT") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            writeln!(f, "{line}").unwrap();
        }
        let _ = std::fs::remove_dir_all(&top);
        assert!(exact);
    }

    /// Rollback returns exactly to the checkpoint and can itself be undone.
    #[tokio::test]
    async fn rollback_is_exact_and_undoable() {
        let Some(top) = setup().await else { return };
        std::fs::write(top.join("keep.txt"), "kept").unwrap();
        let tree = checkpoint(&top, "exact").await.unwrap();
        std::fs::write(top.join("a.txt"), "edited").unwrap();
        std::fs::remove_file(top.join("keep.txt")).unwrap();
        std::fs::create_dir_all(top.join("deep/er")).unwrap();
        std::fs::write(top.join("deep/er/new.txt"), "agent").unwrap();
        let after = write_tree(&top).await.unwrap();
        restore(&top, &tree).await.unwrap();
        assert_eq!(write_tree(&top).await.unwrap(), tree);
        assert!(preview(&top, &tree).await.unwrap().is_empty());
        assert_eq!(bytes(&top, "keep.txt"), b"kept");
        assert!(!top.join("deep/er/new.txt").exists());
        let undo = run(
            &top,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/lumen/checkpoints/",
            ],
            None,
        )
        .await
        .unwrap();
        let undo = undo
            .lines()
            .find(|r| r.contains("before-restore-"))
            .expect("restore keeps the replaced state");
        let undo_tree = run(&top, &["rev-parse", &format!("{undo}^{{tree}}")], None)
            .await
            .unwrap();
        assert_eq!(undo_tree.trim(), after);
        restore(&top, undo_tree.trim()).await.unwrap();
        assert_eq!(bytes(&top, "deep/er/new.txt"), b"agent");
        let _ = std::fs::remove_dir_all(top);
    }

    /// CRLF, mixed endings and eol attributes survive snapshot and restore byte for byte,
    /// even with core.autocrlf enabled in the user's repository.
    #[tokio::test]
    async fn crlf_and_eol_attributes_round_trip_exactly() {
        let Some(top) = setup().await else { return };
        run(&top, &["config", "core.autocrlf", "true"], None)
            .await
            .unwrap();
        std::fs::write(
            top.join(".gitattributes"),
            "*.txt text eol=lf\n*.bat text eol=crlf\n",
        )
        .unwrap();
        let crlf = b"one\r\ntwo\r\n".to_vec();
        let mixed = b"a\nb\r\nc\rd".to_vec();
        let lf_bat = b"@echo off\nexit\n".to_vec();
        std::fs::write(top.join("crlf.txt"), &crlf).unwrap();
        std::fs::write(top.join("mixed.txt"), &mixed).unwrap();
        std::fs::write(top.join("run.bat"), &lf_bat).unwrap();
        std::fs::write(top.join("plain.md"), b"x\r\ny\r\n").unwrap();
        let tree = checkpoint(&top, "crlf").await.unwrap();
        for f in ["crlf.txt", "mixed.txt", "run.bat", "plain.md"] {
            std::fs::write(top.join(f), "changed").unwrap();
        }
        restore(&top, &tree).await.unwrap();
        assert_eq!(bytes(&top, "crlf.txt"), crlf);
        assert_eq!(bytes(&top, "mixed.txt"), mixed);
        assert_eq!(bytes(&top, "run.bat"), lf_bat);
        assert_eq!(bytes(&top, "plain.md"), b"x\r\ny\r\n");
        assert!(preview(&top, &tree).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(top);
    }

    /// A clean/smudge filter (LFS-like) never runs and never alters checkpoint bytes,
    /// even when its driver is required and would fail.
    #[tokio::test]
    async fn filter_drivers_are_neutralized() {
        let Some(top) = setup().await else { return };
        for (k, v) in [
            ("filter.boom.clean", "false"),
            ("filter.boom.smudge", "false"),
            ("filter.boom.required", "true"),
        ] {
            run(&top, &["config", k, v], None).await.unwrap();
        }
        std::fs::write(top.join(".gitattributes"), "*.bin filter=boom\n").unwrap();
        std::fs::write(top.join("data.bin"), b"\x00raw\r\nbytes").unwrap();
        let tree = checkpoint(&top, "filter").await.unwrap();
        std::fs::write(top.join("data.bin"), b"overwritten").unwrap();
        restore(&top, &tree).await.unwrap();
        assert_eq!(bytes(&top, "data.bin"), b"\x00raw\r\nbytes");
        let _ = std::fs::remove_dir_all(top);
    }

    /// External diff, textconv and fsmonitor commands in a repository must never run.
    /// A failing executable makes every accidental invocation visible instead of creating
    /// platform-specific marker files in this cross-platform test.
    #[tokio::test]
    async fn repository_diff_commands_are_neutralized() {
        let Some(top) = setup().await else { return };
        // A failing fsmonitor hook only prints a warning, so it leaves a marker instead.
        let marker = top.parent().unwrap().join(format!(
            "{}-fsmonitor-ran",
            top.file_name().unwrap().to_string_lossy()
        ));
        let hook = format!(
            "echo ran > '{}'",
            marker.to_string_lossy().replace('\\', "/")
        );
        for (key, value) in [
            ("core.fsmonitor", hook.as_str()),
            ("diff.external", "false"),
            ("diff.boom.textconv", "false"),
        ] {
            run(&top, &["config", key, value], None).await.unwrap();
        }
        std::fs::write(top.join(".gitattributes"), "*.txt diff=boom\n").unwrap();
        std::fs::write(top.join("a.txt"), "changed").unwrap();
        let before = checkpoint(&top, "safe-diff").await.unwrap();
        std::fs::write(top.join("a.txt"), "changed again").unwrap();
        assert!(diff_since(&top, &before, 10_000)
            .await
            .unwrap()
            .contains("changed again"));
        assert_eq!(paths_since(&top, &before).await.unwrap(), vec!["a.txt"]);
        assert!(diff_head(&top, 10_000)
            .await
            .unwrap()
            .contains("changed again"));
        let lane = top.parent().unwrap().join(format!(
            "{}-safe-diff",
            top.file_name().unwrap().to_string_lossy()
        ));
        add_lane(&top, &before, &lane, "lumen/safe-diff", "HEAD")
            .await
            .unwrap();
        std::fs::write(lane.join("a.txt"), "from lane").unwrap();
        assert!(lane_patch(&lane, &before)
            .await
            .unwrap()
            .contains("from lane"));
        remove_lane(&top, &lane, "lumen/safe-diff").await;
        // Hooks the repository keeps in its own tree do not run on Lumen's commits either.
        let hooks = top.join(".hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hooked = marker.with_extension("hook");
        let script = hooks.join("post-commit");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho ran > '{}'\n",
                hooked.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        run(&top, &["config", "core.hooksPath", ".hooks"], None)
            .await
            .unwrap();
        assert!(commit_all(&top, "guarded").await.unwrap().is_some());
        assert!(!hooked.exists(), "a repository hook ran");
        assert!(!marker.exists(), "the repository fsmonitor hook ran");
        let _ = std::fs::remove_dir_all(top);
    }

    /// Concurrent snapshots use private indexes: identical trees, user index untouched.
    #[tokio::test]
    async fn concurrent_checkpoints_are_isolated() {
        let Some(top) = setup().await else { return };
        std::fs::write(top.join("a.txt"), "dirty").unwrap();
        std::fs::write(top.join("new.txt"), "untracked").unwrap();
        let runs = (0..6).map(|i| {
            let top = top.clone();
            async move { checkpoint(&top, &format!("c{i}")).await }
        });
        let trees = futures_util::future::join_all(runs).await;
        let first = trees[0].clone().unwrap();
        assert!(trees.iter().all(|t| t.as_ref().unwrap() == &first));
        let status = run(&top, &["status", "--porcelain"], None).await.unwrap();
        assert!(status.contains(" M a.txt") && status.contains("?? new.txt"));
        let _ = std::fs::remove_dir_all(top);
    }
}
