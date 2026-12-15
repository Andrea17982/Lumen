use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Gpt,
    Antigravity,
    Ollama,
    Opencode,
    Cursor,
    Droid,
    Openaiapi,
    Anthropicapi,
    Googleapi,
}
impl Provider {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        use serde::de::value::{Error, StrDeserializer};
        Self::deserialize(StrDeserializer::<Error>::new(id)).ok()
    }

    pub(crate) fn id(&self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::String(id)) => id,
            _ => unreachable!("provider is a unit enum serialized as a string"),
        }
    }

    pub fn is_api(&self) -> bool {
        matches!(self, Self::Openaiapi | Self::Anthropicapi | Self::Googleapi)
    }
    pub fn binary(&self) -> &str {
        match self {
            Self::Claude => "claude",
            Self::Gpt => "codex",

            Self::Antigravity => "agy",
            Self::Ollama => "ollama",
            Self::Opencode => "opencode",
            Self::Cursor => "cursor-agent",
            Self::Droid => "droid",
            Self::Openaiapi => "openai-api",
            Self::Anthropicapi => "anthropic-api",
            Self::Googleapi => "google-api",
        }
    }
    pub fn env(&self) -> &str {
        match self {
            Self::Claude => "CLAUDE_CONFIG_DIR",
            Self::Gpt => "CODEX_HOME",

            Self::Antigravity => "HOME",
            Self::Ollama => "",
            Self::Opencode
            | Self::Cursor
            | Self::Droid
            | Self::Openaiapi
            | Self::Anthropicapi
            | Self::Googleapi => "",
        }
    }
    /// Order for rate-limit and quota fallback: subscriptions first, local last.
    pub fn fallback_rank(&self) -> u8 {
        match self {
            Self::Claude | Self::Gpt => 0,
            // Emergency chain: OpenCode first, then the weaker declared fallbacks.
            Self::Opencode => 1,
            Self::Antigravity => 2,
            Self::Openaiapi | Self::Anthropicapi | Self::Googleapi => 3,
            Self::Ollama => 4,
            // Explicit selection only; never reached by the Auto chain.
            Self::Cursor | Self::Droid => 5,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub provider: Provider,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    pub status: String,
    pub workspace: String,
    pub updated_at: i64,
    pub workspace_id: Option<String>,
    pub access_mode: AccessMode,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub folder: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccessMode {
    #[default]
    ReadOnly,
    FileEdits,
    Autopilot,
    /// Claude asks the user, through the Gatekeeper, before each action that needs permission.
    Ask,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_id: Option<String>,
    pub name: String,
    pub description: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
    pub is_default: bool,
}
impl ModelInfo {
    pub fn resolved_model(&self) -> &str {
        self.resolved_id.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct ClaudeModels {
    pub fable: bool,
    pub mythos: bool,
}
impl ClaudeModels {
    pub fn allows(self, model: &ModelInfo) -> bool {
        let allows = |text: &str| {
            text.split(|c: char| !c.is_ascii_alphanumeric())
                .all(|word| match word.to_ascii_lowercase().as_str() {
                    "fable" => self.fable,
                    "mythos" => self.mythos,
                    _ => true,
                })
        };
        allows(&model.id)
            && model
                .resolved_id
                .as_deref()
                .map_or_else(|| allows(&model.name), allows)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub text: String,
    pub activity: Vec<Activity>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub kind: String,
    pub text: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunOptions {
    pub mode: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: String,
    #[serde(default)]
    pub write_access: bool,
    #[serde(default)]
    pub auto_policy: AutoPolicy,
    #[serde(default)]
    pub access_mode: Option<AccessMode>,
    /// Cross-audit the answer with the other provider.
    #[serde(default)]
    pub auto_review: bool,
    /// Workspace-relative files to include in the prompt.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Assistant message being audited; its turn's diff is attached.
    #[serde(default)]
    pub audit_of: Option<String>,
    #[serde(default)]
    pub resume_only: bool,
    /// Set by the daemon only (routines, continuations): the user already chose this route,
    /// so Auto does not ask to confirm its choice. Never read from a client.
    #[serde(skip)]
    pub route_chosen: bool,
    /// Set only by the authenticated remote gateway. Never deserialized from a client.
    #[serde(skip)]
    pub remote_project: Option<String>,
}
impl RunOptions {
    pub fn access(&self) -> AccessMode {
        if self.remote_project.is_some() {
            return AccessMode::ReadOnly;
        }
        self.access_mode.unwrap_or(if self.write_access {
            AccessMode::FileEdits
        } else {
            AccessMode::ReadOnly
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub provider: Provider,
    pub account_id: String,
    pub model: Option<String>,
    pub effort: String,
    pub strategy: String,
    pub reason: String,
    pub partner_account: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    pub session_id: String,
    pub message_id: String,
    pub kind: String,
    pub text: String,
}
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoPolicy {
    Budget,
    #[default]
    Default,
    Quality,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub used_percent: f64,
    pub resets_at: i64,
    pub window_minutes: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountUsage {
    pub account_id: String,
    pub windows: Vec<UsageWindow>,
    pub updated_at: i64,
    pub source: String,
}

/// The user's own CLI home (`~/.claude`, `~/.codex`, `~/.gemini`), honouring an inherited
/// override.
fn global_home(p: &Provider) -> Option<std::path::PathBuf> {
    let (var, dir) = match p {
        Provider::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
        Provider::Gpt => ("CODEX_HOME", ".codex"),
        // agy has no home variable: Lumen isolates it by moving HOME/USERPROFILE.
        Provider::Antigravity => ("", ".gemini"),
        _ => return None,
    };
    if let Some(v) = std::env::var_os(var).filter(|v| !var.is_empty() && !v.is_empty()) {
        return Some(v.into());
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(std::path::PathBuf::from(home).join(dir))
}

/// Where the user's global instructions go in an isolated account home, and which files and
/// folders they are. agy reads `~/.gemini/GEMINI.md` and `~/.gemini/AGENTS.md` (verified with agy
/// 1.5.30 on 15/12/2026); its skills folder is not verified, so it is not mirrored.
fn instruction_layout(
    p: &Provider,
    config: &std::path::Path,
) -> (
    std::path::PathBuf,
    &'static [&'static str],
    &'static [&'static str],
) {
    match p {
        Provider::Claude => (
            config.to_path_buf(),
            &["CLAUDE.md"],
            &["skills", "agents", "commands"],
        ),
        Provider::Antigravity => (config.join(".gemini"), &["GEMINI.md", "AGENTS.md"], &[]),
        _ => (
            config.to_path_buf(),
            &["AGENTS.md", "AGENTS.override.md"],
            &["skills", "prompts"],
        ),
    }
}

/// Copies the user's global instructions and skills into an isolated account home, so a turn in
/// Lumen follows the same personal rules as the native CLI. Credentials and settings stay
/// isolated: only instruction files and skill/agent/command folders are mirrored.
pub fn share_global_instructions(p: &Provider, config: &std::path::Path) {
    let Some(home) = global_home(p) else { return };
    share_from(p, &home, config);
}

fn share_from(p: &Provider, home: &std::path::Path, config: &std::path::Path) {
    let (target, files, dirs) = instruction_layout(p, config);
    let same = match (dunce::canonicalize(home), dunce::canonicalize(&target)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if same || !home.is_dir() {
        return;
    }
    for f in files {
        mirror_file(&home.join(f), &target.join(f));
    }
    for d in dirs {
        mirror_dir(&home.join(d), &target.join(d), 0);
    }
}

fn mirror_file(from: &std::path::Path, to: &std::path::Path) {
    let Ok(meta) = std::fs::metadata(from) else {
        return;
    };
    if !meta.is_file() || meta.len() > 2_000_000 {
        return;
    }
    let Ok(data) = std::fs::read(from) else {
        return;
    };
    if std::fs::read(to).ok().as_deref() == Some(&data[..]) {
        return;
    }
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(to, data);
}

pub(crate) fn mirror_dir(from: &std::path::Path, to: &std::path::Path, depth: u8) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            mirror_dir(&e.path(), &to.join(&name), depth + 1);
        } else if kind.is_file() {
            mirror_file(&e.path(), &to.join(&name));
        }
    }
}

#[cfg(test)]
mod share_tests {
    use super::*;

    #[test]
    fn mirrors_instructions_and_skills_only() {
        let root = std::env::temp_dir().join(format!("lumen-share-{}", std::process::id()));
        let (home, iso) = (root.join("home"), root.join("iso"));
        std::fs::create_dir_all(home.join("skills/a")).unwrap();
        std::fs::write(home.join("CLAUDE.md"), "rules").unwrap();
        std::fs::write(home.join("skills/a/SKILL.md"), "skill").unwrap();
        std::fs::write(home.join(".credentials.json"), "secret").unwrap();
        std::fs::create_dir_all(&iso).unwrap();
        mirror_file(&home.join("CLAUDE.md"), &iso.join("CLAUDE.md"));
        mirror_dir(&home.join("skills"), &iso.join("skills"), 0);
        assert_eq!(
            std::fs::read_to_string(iso.join("CLAUDE.md")).unwrap(),
            "rules"
        );
        assert_eq!(
            std::fs::read_to_string(iso.join("skills/a/SKILL.md")).unwrap(),
            "skill"
        );
        assert!(!iso.join(".credentials.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn antigravity_gets_the_global_gemini_rules_native_agy_reads() {
        let root = std::env::temp_dir().join(format!("lumen-share-agy-{}", std::process::id()));
        let (home, iso) = (root.join("home").join(".gemini"), root.join("iso"));
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(home.join("GEMINI.md"), "gemini rules").unwrap();
        std::fs::write(home.join("AGENTS.md"), "agents rules").unwrap();
        std::fs::write(home.join("config").join("mcp_config.json"), "{}").unwrap();
        std::fs::write(home.join("oauth_creds.json"), "secret").unwrap();
        std::fs::create_dir_all(&iso).unwrap();
        share_from(&Provider::Antigravity, &home, &iso);
        let gemini = iso.join(".gemini");
        assert_eq!(
            std::fs::read_to_string(gemini.join("GEMINI.md")).unwrap(),
            "gemini rules"
        );
        assert_eq!(
            std::fs::read_to_string(gemini.join("AGENTS.md")).unwrap(),
            "agents rules"
        );
        assert!(!gemini.join("oauth_creds.json").exists());
        assert!(!gemini.join("config").exists());
        // Running again from the isolated home itself copies nothing onto itself.
        share_from(&Provider::Antigravity, &gemini, &iso);
        let _ = std::fs::remove_dir_all(&root);
    }
}
