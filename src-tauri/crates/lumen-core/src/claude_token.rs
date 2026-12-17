//! Claude Code's official long-lived sign-in (owner decision of 5/12/2026). Lumen's in-app
//! sign-in runs `claude setup-token`, which prints a token valid for one year. The token goes to
//! the OS keychain and reaches only that account's Claude Code, as `CLAUDE_CODE_OAUTH_TOKEN`.
//! Unlike the rotating sign-in in `.credentials.json`, it is never renewed, so no copy, crash or
//! concurrent renewal can revoke it. The account folder keeps only the dates, never the token.
use std::path::Path;

const SERVICE: &str = "io.github.andrea17982.lumen.claude-token";
const MARKER: &str = "long-sign-in.json";
const PREFIX: &str = "sk-ant-oat01-";
/// Tokens of `claude setup-token` 2.1.x are about 108 characters. A wrapped token is joined only
/// up to this length, so a word printed right under an unwrapped one is never glued to it.
const WRAPPED_BELOW: usize = 100;
/// What `claude setup-token` promises; Lumen shows the date and asks again before it.
const LIFETIME_MS: i64 = 365 * 24 * 60 * 60 * 1000;
pub(crate) const ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

fn entry(id: &str) -> Result<keyring::Entry, String> {
    uuid::Uuid::parse_str(id).map_err(|_| "Invalid Claude account")?;
    keyring::Entry::new(SERVICE, id).map_err(|_| "OS keychain unavailable".into())
}

fn id_of(dir: &Path) -> Option<&str> {
    dir.file_name()?.to_str()
}

static ANSI: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
        .expect("ANSI pattern")
});

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// The token `claude setup-token` printed. A narrow, piped output may wrap it: a following line
/// made only of token characters continues it.
pub(crate) fn extract(output: &str) -> Option<String> {
    let plain = ANSI.replace_all(output, "");
    // The last one: a screen may have drawn part of it before the whole line.
    let start = plain.rfind(PREFIX)?;
    let mut lines = plain[start..].lines();
    let first = lines.next()?;
    let mut token: String = first.chars().take_while(|c| token_char(*c)).collect();
    if token.len() == first.trim_end().len() {
        for line in lines {
            let line = line.trim();
            if token.len() >= WRAPPED_BELOW || line.is_empty() || !line.chars().all(token_char) {
                break;
            }
            token.push_str(line);
        }
    }
    (token.len() >= PREFIX.len() + 40).then_some(token)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marker {
    created_at: i64,
    expires_at: i64,
}

/// Overwrites a string that held the token before freeing it (best effort: earlier copies made
/// while reading the CLI's output are not reachable).
pub(crate) fn wipe(text: String) {
    wipe_bytes(text.into_bytes());
}

/// Overwrites the whole buffer, spare capacity included (bytes may have been moved there).
pub(crate) fn wipe_bytes(mut bytes: Vec<u8>) {
    let capacity = bytes.capacity();
    bytes.clear();
    bytes.resize(capacity, 0);
    std::hint::black_box(&bytes);
}

/// Stores the token in the keychain and the dates in the account folder; neither is left
/// without the other.
pub(crate) fn save(dir: &Path, token: &str) -> Result<i64, String> {
    let id = id_of(dir).ok_or("Invalid Claude account folder")?;
    entry(id)?
        .set_password(token)
        .map_err(|_| "Cannot save the Claude sign-in in the OS keychain".to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let marker = Marker {
        created_at: now,
        expires_at: now + LIFETIME_MS,
    };
    let written = serde_json::to_string(&marker)
        .map_err(|e| e.to_string())
        .and_then(|text| std::fs::write(dir.join(MARKER), text).map_err(|e| e.to_string()));
    if let Err(e) = written {
        // set_password already replaced any earlier token: drop both, never one without the other.
        let _ = entry(id).map(|e| e.delete_credential());
        let _ = std::fs::remove_file(dir.join(MARKER));
        return Err(format!("Cannot save the Claude sign-in: {e}"));
    }
    Ok(marker.expires_at)
}

/// When the long sign-in of the account folder ends, if it has one.
pub(crate) fn expires(dir: &Path) -> Option<i64> {
    if dir.as_os_str().is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(dir.join(MARKER)).ok()?;
    serde_json::from_str::<Marker>(&text)
        .ok()
        .map(|m| m.expires_at)
}

/// The token for a Claude Code process of this account folder. The keychain is asked only when
/// the folder has a long sign-in, so other folders (tests, temporary ones) never reach it.
///
/// An ended sign-in gives nothing: an expired token would hide any other sign-in of the folder.
/// The date is Lumen's own (one year from the sign-in); the CLI does not report it.
/// Keychain calls are local and fast with Windows Credential Manager.
pub(crate) fn token_for(dir: &Path) -> Option<String> {
    if expires(dir)? <= chrono::Utc::now().timestamp_millis() {
        return None;
    }
    match entry(id_of(dir)?).ok()?.get_password() {
        Ok(token) => Some(token),
        Err(e) => {
            eprintln!(
                "lumen: the one-year Claude sign-in of {} is not in the OS keychain: {e}",
                dir.display()
            );
            None
        }
    }
}

/// Until when the folder's one-year sign-in works: both its dates and its keychain entry exist.
pub(crate) fn active_until(dir: &Path) -> Option<i64> {
    let until = expires(dir)?;
    let present = entry(id_of(dir)?).ok()?.get_password().map(wipe).is_ok();
    present.then_some(until)
}

/// Removes the token and its dates (account removed, or replaced by a new sign-in).
/// The keychain entry goes first, so a failure never leaves a token without its marker. An
/// account that never had a long sign-in does not need the keychain at all.
pub(crate) fn forget(dir: &Path) -> Result<(), String> {
    // The marker may be missing or damaged while the token is still stored: a failed
    // removal then matters as much as with the marker, or the token is left untracked.
    let had = expires(dir).is_some() || dir.join(MARKER).exists();
    if let Some(id) = id_of(dir) {
        let removed = entry(id).and_then(|e| match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("Cannot remove the Claude sign-in from the OS keychain".into()),
        });
        if had {
            removed?;
        } else if let Err(e) = removed {
            eprintln!("Lumen: {e}");
        }
    }
    let _ = std::fs::remove_file(dir.join(MARKER));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str =
        "sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-abcdefghijklmnopqrs";
    /// Real tokens are about this long.
    const _: () = assert!(TOKEN.len() == 108);

    #[test]
    fn the_printed_token_is_found() {
        let out = format!(
            "✓ Long-lived authentication token created successfully!\n\nYour OAuth token (valid for 1 year):\n\n{TOKEN}\n\nStore this token securely. You won't be able to see it again.\n"
        );
        assert_eq!(extract(&out).as_deref(), Some(TOKEN));
    }

    #[test]
    fn a_wrapped_or_coloured_token_is_joined() {
        let (head, tail) = TOKEN.split_at(60);
        let out = format!(
            "Your OAuth token:\n\x1b[1m{head}\n  {tail}\x1b[22m\n\nStore this token securely.\n"
        );
        assert_eq!(extract(&out).as_deref(), Some(TOKEN));
    }

    #[test]
    fn no_token_or_a_short_one_is_none() {
        assert_eq!(extract("Paste code here if prompted > "), None);
        assert_eq!(extract("sk-ant-oat01-short\n"), None);
        // Text after the token on the same line ends it there: nothing from the next line joins.
        let out = format!("token: {TOKEN} (keep it)\nnext\n");
        assert_eq!(extract(&out).as_deref(), Some(TOKEN));
    }

    #[test]
    fn a_word_under_an_unwrapped_token_is_not_glued_to_it() {
        let out = format!("{TOKEN}\nDone\n");
        assert_eq!(extract(&out).as_deref(), Some(TOKEN));
        let crlf = format!("Your token:\r\n{TOKEN}\r\n\r\nStore it.\r\n");
        assert_eq!(extract(&crlf).as_deref(), Some(TOKEN));
    }

    #[test]
    fn an_ended_or_broken_sign_in_gives_no_token() {
        let dir = crate::test_support::TempDir::new("lumen-claude-token-ended");
        let ended = Marker {
            created_at: 0,
            expires_at: chrono::Utc::now().timestamp_millis() - 1,
        };
        std::fs::write(dir.join(MARKER), serde_json::to_string(&ended).unwrap()).unwrap();
        // Expired: no keychain read at all, so no token to hide another sign-in.
        assert_eq!(token_for(&dir), None);
        std::fs::write(dir.join(MARKER), "not json").unwrap();
        assert_eq!(expires(&dir), None);
        assert_eq!(token_for(&dir), None);
    }

    #[test]
    fn a_folder_without_a_long_sign_in_never_reaches_the_keychain() {
        let dir = crate::test_support::TempDir::new("lumen-claude-token");
        assert_eq!(expires(&dir), None);
        assert_eq!(token_for(&dir), None);
    }
}
