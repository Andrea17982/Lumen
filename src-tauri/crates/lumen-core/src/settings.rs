//! Small persisted preferences that the backend needs (frontend-only ones stay in localStorage).
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

/// Optional Orchestra caps; `None` and missing thresholds mean no cap of the user's own.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OrchestraLimits {
    pub max_concurrent: Option<usize>,
    pub max_subtasks: Option<usize>,
    /// Wall-clock minutes after which no new subtask starts (default 120).
    pub max_minutes: Option<u64>,
    /// Used percentage per provider id at which it gets no new work.
    pub quota_thresholds: HashMap<String, f64>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CodeMode {
    Off,
    /// Classic calls first; scripts once a turn needs many calls or large results.
    #[default]
    Auto,
    On,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Optional Lumen validation after a native turn; CLI-run checks stay native and unaffected.
    pub verify_changes: bool,
    pub capture_hotkey: bool,
    /// Retry a rate-limited turn on the other provider.
    pub auto_fallback: bool,
    /// Run the project's check after file edits and send failures back (max 3 attempts).
    pub self_heal: bool,
    /// Cross-audit rounds for Auto-review (1–3).
    pub review_rounds: u8,
    /// The window's X hides Lumen to the notification area.
    pub close_to_tray: bool,
    /// Start Lumen when the user signs in.
    pub open_at_login: bool,
    /// Pinned Ollama model; empty lets Lumen choose the largest installed one.
    pub ollama_model: String,
    /// The one-time "still running in the notification area" notice was shown.
    pub tray_hint_shown: bool,
    pub orchestra_limits: OrchestraLimits,
    /// Add repository-map locations of identifiers a request mentions to its prompt.
    pub repo_context: bool,
    pub code_mode: CodeMode,
    /// The user picked `code_mode` in Settings. Before 0.13 `off` was only the saved default.
    pub code_mode_chosen: bool,
    /// Exact local Ollama model IDs explicitly enabled for Code Mode.
    pub ollama_code_models: Vec<String>,
    /// Per-provider emergency model (e.g. `opencode` → `opencode-go/qwen4-max`); empty means Auto
    /// picks one of the curated tier models when the primary accounts are out of quota.
    pub emergency_models: HashMap<String, String>,
    /// RLM effort for provider models without a mapped native reasoning effort.
    pub(crate) rlm_effort: crate::rlm::Effort,
    /// Auto shows its model and reasoning before a request runs, so the user can keep it or
    /// pick another; Lumen learns from those choices (`personal.rs`).
    pub confirm_auto: bool,
    pub intelligence: bool,
    pub intelligence_online: bool,
    pub intelligence_learning: bool,
    pub intelligence_repair: bool,
    pub intelligence_api_pricing: bool,
    pub intelligence_strategy: crate::intelligence::Strategy,
    pub intelligence_benchmarks: u8,
    /// Every agent gets `context::LEAN_RULES`: terse replies, the smallest change, a lean
    /// context. Adapted from Chisle (MIT).
    pub lean_replies: bool,
    /// Claude Code in Autopilot runs shell commands through the bundled RTK, which prints a
    /// compact view of known commands' output (`compact_shell.rs`).
    pub compact_shell: bool,
    /// Auto answers agents' clarifying questions itself; off, every question waits for the user.
    pub auto_answers: bool,
    /// OpenCode, UnleashedAPI and Antigravity are emergency agents unless listed here: Auto then uses them
    /// also while Claude and ChatGPT still have quota.
    pub auto_peers: Vec<String>,
}
impl Default for AppSettings {
    fn default() -> Self {
        Self {
            verify_changes: false,
            capture_hotkey: false,
            auto_fallback: true,
            self_heal: true,
            review_rounds: 1,
            close_to_tray: true,
            open_at_login: false,
            ollama_model: String::new(),
            tray_hint_shown: false,
            orchestra_limits: OrchestraLimits::default(),
            repo_context: true,
            code_mode: CodeMode::Auto,
            code_mode_chosen: false,
            ollama_code_models: Vec::new(),
            emergency_models: HashMap::new(),
            rlm_effort: crate::rlm::Effort::Medium,
            confirm_auto: true,
            intelligence: true,
            intelligence_online: false,
            intelligence_learning: true,
            intelligence_repair: true,
            intelligence_api_pricing: false,
            intelligence_strategy: Default::default(),
            intelligence_benchmarks: 0,
            lean_replies: true,
            compact_shell: true,
            auto_answers: true,
            auto_peers: Vec::new(),
        }
    }
}
impl AppSettings {
    pub fn load(root: &Path) -> Self {
        let path = root.join("settings.json");
        let mut settings: Self = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                // Defaults for now, but the user's choices are kept for recovery.
                eprintln!("Lumen: settings.json is unreadable, using defaults: {e}");
                let _ = std::fs::write(root.join("settings.json.damaged"), &bytes);
                Self::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                eprintln!("Lumen: settings.json cannot be read, using defaults: {e}");
                Self::default()
            }
        };
        if settings.code_mode == CodeMode::Off && !settings.code_mode_chosen {
            settings.code_mode = CodeMode::Auto;
        }
        settings
    }
    /// The service's settings at start: choices Lumen now makes are written back over saved
    /// ones, because every later reader takes them from this file.
    pub fn load_managed(root: &Path) -> Self {
        let mut settings = Self::load(root);
        let before = serde_json::to_value(&settings).ok();
        settings.fix_managed();
        if serde_json::to_value(&settings).ok() != before {
            if let Err(e) = settings.save(root) {
                eprintln!("Lumen: managed settings could not be saved: {e}");
            }
        }
        settings
    }
    /// Choices Lumen makes for the user. Settings no longer offers them, so a value saved by
    /// an earlier version must not stay in force with no way to change it.
    fn fix_managed(&mut self) {
        let managed = Self::default();
        self.self_heal = managed.self_heal;
        self.intelligence_learning = managed.intelligence_learning;
        self.intelligence_online = managed.intelligence_online;
        self.intelligence_repair = managed.intelligence_repair;
        self.intelligence_api_pricing = managed.intelligence_api_pricing;
        self.intelligence_strategy = managed.intelligence_strategy;
        self.intelligence_benchmarks = managed.intelligence_benchmarks;
    }
    pub fn save(&self, root: &Path) -> Result<(), String> {
        // Atomic: a turn reading settings while they are saved never sees half a file.
        crate::write_atomic(
            &root.join("settings.json"),
            &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
    pub fn validate(&mut self) -> Result<(), String> {
        self.fix_managed();
        self.auto_peers
            .retain(|p| ["opencode", "unleashedapi", "antigravity"].contains(&p.as_str()));
        self.auto_peers.sort();
        self.auto_peers.dedup();
        self.review_rounds = self.review_rounds.clamp(1, 3);
        self.ollama_model = self.ollama_model.trim().chars().take(120).collect();
        let l = &mut self.orchestra_limits;
        l.max_concurrent = l.max_concurrent.filter(|&n| n >= 1).map(|n| n.min(32));
        l.max_subtasks = l.max_subtasks.filter(|&n| n >= 1).map(|n| n.min(999));
        l.quota_thresholds.retain(|p, v| {
            ["claude", "gpt", "antigravity"].contains(&p.as_str())
                && v.is_finite()
                && *v > 0.0
                && *v < 100.0
        });
        self.emergency_models.retain(|provider, model| {
            ["opencode", "unleashedapi", "cursor", "droid"].contains(&provider.as_str())
                && !model.is_empty()
                && model.len() <= 100
                && model
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._:/[]".contains(c))
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_settings_file_with_the_old_orchestra_switch_still_loads() {
        let s: AppSettings =
            serde_json::from_str(r#"{"orchestra":true,"autoFallback":false}"#).unwrap();
        assert!(!s.auto_fallback);
        assert!(!serde_json::to_string(&s).unwrap().contains("orchestra\""));
    }

    #[test]
    fn old_settings_files_get_new_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"autoFallback":false}"#).unwrap();
        assert!(!s.auto_fallback && s.close_to_tray && !s.open_at_login);
        assert!(s.ollama_model.is_empty() && s.self_heal);
        assert!(s.ollama_code_models.is_empty());
        assert!(s.confirm_auto && s.lean_replies && s.compact_shell);
        let saved = serde_json::to_value(&s).unwrap();
        assert_eq!(saved["compactShell"], true);
    }
    #[test]
    fn choices_lumen_now_makes_replace_saved_ones() {
        let f = crate::test_support::Fixture::new();
        std::fs::write(
            f.root.join("settings.json"),
            r#"{"selfHeal":false,"intelligenceRepair":false,"intelligenceOnline":true,"intelligenceBenchmarks":5,"intelligence":false,"verifyChanges":true}"#,
        )
        .unwrap();
        let mut s = AppSettings::load_managed(&f.root);
        assert!(AppSettings::load(&f.root).intelligence_repair);
        assert!(s.self_heal && s.intelligence_repair && !s.intelligence_online);
        assert_eq!(s.intelligence_benchmarks, 0);
        // The two switches the user still has are kept.
        assert!(!s.intelligence && s.verify_changes);
        assert!(s.auto_answers && s.auto_peers.is_empty());
        s.auto_peers = vec![
            "unleashedapi".into(),
            "opencode".into(),
            "cursor".into(),
            "opencode".into(),
        ];
        s.validate().unwrap();
        assert_eq!(s.auto_peers, ["opencode", "unleashedapi"]);
    }
    #[test]
    fn saved_off_becomes_auto_unless_chosen() {
        let f = crate::test_support::Fixture::new();
        let write = |text: &str| std::fs::write(f.root.join("settings.json"), text).unwrap();
        write(r#"{"codeMode":"off"}"#);
        assert_eq!(AppSettings::load(&f.root).code_mode, CodeMode::Auto);
        write(r#"{"codeMode":"off","codeModeChosen":true}"#);
        assert_eq!(AppSettings::load(&f.root).code_mode, CodeMode::Off);
        write(r#"{"codeMode":"on"}"#);
        assert_eq!(AppSettings::load(&f.root).code_mode, CodeMode::On);
        assert_eq!(AppSettings::default().code_mode, CodeMode::Auto);
    }
}
