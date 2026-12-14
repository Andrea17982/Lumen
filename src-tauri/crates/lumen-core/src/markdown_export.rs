use crate::{models::Message, store::Store, CoreRef};
use regex::Regex;
use std::sync::LazyLock;

// Mask before crossing IPC. Treat even titles, code and diagnostic output as untrusted.
fn mask(text: &str) -> String {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)-----BEGIN [^-\r\n]*PRIVATE KEY-----[\s\S]*?(?:-----END [^-\r\n]*PRIVATE KEY-----|\z)",
        r"|(?:sk-|rk-|[srp]k_(?:test|live)_|dop_v1_|npm_|pypi-|gh[pousr]_|github_pat_|glpat-|xox[baprs]-|AIza|AKIA|ASIA|LUMEN-)[\w./+=…-]+",
        r"|[0-9a-f]{32,}|--(?:api-key|token|password|secret)\s+\S+",
        r"|eyJ[\w-]+\.[\w-]+\.[\w-]+",
        r"|(?:bearer|basic)\s+\S+",
        r"|://[^/\s@]+:[^/\s@]+@",
        r#"|[\w.-]*(?:key|token|password|passwd|secret|authorization|cookie|credential|connectionstring|signature|pwd)["'\\]*\s*[:=]\s*[^\r\n]+"#,
        r"|[A-Za-z0-9_+/=-]{36,}"
    )).unwrap()
    });
    SECRET.replace_all(text, "[REDACTED]").into_owned()
}

fn block(out: &mut String, kind: &str, text: &str) {
    let clean = mask(text);
    let fence = "\x60".repeat(
        3.max(
            clean
                .split(|c| c != '\x60')
                .map(str::len)
                .max()
                .unwrap_or(0)
                + 1,
        ),
    );
    out.push_str(&format!("{fence}{kind}\n{clean}\n{fence}\n\n"));
}

fn change(text: &str) -> String {
    // Claude Edit records the actual before/after strings, not a unified patch.
    if let Some(raw) = text.strip_prefix("Edit\n") {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
            if let (Some(old), Some(new)) =
                (value["old_string"].as_str(), value["new_string"].as_str())
            {
                let path = value["file_path"].as_str().unwrap_or_default();
                return format!(
                    "--- {path}\n+++ {path}\n-{}\n+{}",
                    old.replace('\n', "\n-"),
                    new.replace('\n', "\n+")
                );
            }
        }
    }
    text.to_owned()
}

fn conversation(out: &mut String, title: &str, messages: &[Message], it: bool) {
    let title = mask(title).replace(['\r', '\n'], " ");
    out.push_str("# ");
    for c in title.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\')
        }
        out.push(c);
    }
    out.push_str("\n\n");
    for message in messages {
        out.push_str(match (message.role.as_str(), it) {
            ("user", true) => "## Tu\n\n",
            ("user", false) => "## You\n\n",
            _ => "## Lumen\n\n",
        });
        block(out, "text", &message.text);
        for a in &message.activity {
            match a.kind.as_str() {
                "file" | "diff" | "patch" => block(out, "diff", &change(&a.text)),
                "validation" | "verify" | "check" => {
                    out.push_str(if it {
                        "### Verifiche\n\n"
                    } else {
                        "### Checks\n\n"
                    });
                    block(out, "text", &a.text);
                }
                _ => {}
            }
        }
    }
}

fn render(store: &Store, id: &str, project: bool, it: bool) -> Result<String, String> {
    let ids = if project {
        store.with(|c| {
            let mut query = c.prepare(
                "SELECT s.id FROM sessions s JOIN workspaces w ON w.id=?1
              WHERE s.workspace_id=w.id OR (s.workspace_id IS NULL AND s.workspace=w.folder)
              ORDER BY s.updated_at,s.id",
            )?;
            let rows = query.query_map([id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?
    } else {
        vec![id.to_owned()]
    };
    if ids.is_empty() {
        return Err("No conversations".into());
    }
    let mut out = String::new();
    for session in ids {
        let title = store.session(&session)?.title;
        let bytes: i64 = store.with(|c| {
            c.query_row(
            "SELECT coalesce(sum(length(cast(text AS BLOB))),0) FROM messages WHERE session_id=?1",
            [&session],|r|r.get(0))
        })?;
        if bytes > 16 * 1024 * 1024 {
            return Err("Export too large".into());
        }
        conversation(&mut out, &title, &store.messages(&session)?, it);
        if out.len() > 16 * 1024 * 1024 {
            return Err("Export too large".into());
        }
    }
    Ok(out)
}

#[crate::command]
fn export_markdown(
    core: CoreRef<'_>,
    id: String,
    project: bool,
    it: bool,
) -> Result<String, String> {
    if !crate::license::pro_active(&core.root) {
        return Err("Pro required".into());
    }
    let text = render(&core.store, &id, project, it)?;
    if !crate::license::pro_active(&core.root) {
        return Err("Pro required".into());
    }
    Ok(text)
}

#[test]
fn masks_transcript_and_checks_and_contains_markdown() {
    use crate::models::Activity;
    for key in [
        "sk_live_private",
        "rk_test_private",
        "pk_live_private",
        "dop_v1_private",
        "--api-key private",
        "0123456789abcdef0123456789abcdef",
        "Bearer private",
        "API_TOKEN=private",
    ] {
        assert_eq!(mask(key), "[REDACTED]");
    }
    assert_eq!(
        change("Edit\n{\"file_path\":\"a\",\"old_string\":\"x\",\"new_string\":\"y\"}"),
        "--- a\n+++ a\n-x\n+y"
    );
    let message=Message{id:"m".into(),role:"assistant".into(),
      text:"sk-ant-private\n\x60\x60\x60\n![image](https://example.org)\n-----BEGIN PRIVATE KEY-----\nprivate\n-----END PRIVATE KEY-----".into(),
      activity:vec![
        Activity{kind:"file".into(),text:"+API_KEY=private".into()},
        Activity{kind:"validation".into(),text:"failed\n{\"password\":\"private\"}".into()},
        Activity{kind:"native".into(),text:"private".into()}]};
    let mut out = String::new();
    conversation(&mut out, "ghp_private", &[message], false);
    assert!(!out.contains("private"));
    assert!(out.contains("failed") && out.contains("\x60\x60\x60diff"));
    assert!(out.contains("\x60\x60\x60\x60text"));
}
