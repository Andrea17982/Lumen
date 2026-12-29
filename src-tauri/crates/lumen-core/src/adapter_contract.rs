//! Capabilities of Lumen's adapters, not a probe of an installed CLI or account.
//! Keep execution decisions and the settings matrix on the same declaration.
use crate::models::Provider;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureCategory {
    Cancelled,
    Quota,
    Unavailable,
    Permission,
    Authentication,
    Failed,
}

/// Stable runtime failure envelope; raw CLI logs are never part of this contract.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub schema_version: u8,
    pub category: FailureCategory,
    pub message: String,
    pub retry_at: Option<i64>,
}
impl Failure {
    pub fn new(error: &str, retry_at: Option<i64>) -> Self {
        let text = error.to_lowercase();
        let category = if error == "Cancelled" {
            FailureCategory::Cancelled
        } else if crate::limits::is_rate_limit(error) {
            FailureCategory::Quota
        } else if text.contains("unavailable") || text.contains("not found") {
            FailureCategory::Unavailable
        } else if text.contains("permission") || text.contains("denied") {
            FailureCategory::Permission
        } else if text.contains("login") || text.contains("authentication") {
            FailureCategory::Authentication
        } else {
            FailureCategory::Failed
        };
        Self {
            schema_version: 1,
            category,
            message: crate::turns::friendly(error),
            retry_at: if category == FailureCategory::Quota {
                retry_at
            } else {
                None
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    Available,
    Limited,
    Unavailable,
}

#[derive(Serialize)]
pub struct Capability {
    pub support: Support,
    pub note: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterContract {
    pub provider: Provider,
    pub label: &'static str,
    pub native_resume: Capability,
    pub ask_first: Capability,
    pub native_skills: Capability,
    pub shared_tools: Capability,
    pub input_usage: Capability,
    pub turn_cost: Capability,
    pub cancellation: Capability,
    pub permission_profiles: Capability,
    pub streaming: Capability,
    pub input_images: Capability,
    pub subagents: Capability,
    pub native_extensions: Capability,
    /// What a project's own agent configuration can still do in Read only, Ask first and File edits.
    pub project_configuration: Capability,
    pub model_change: Capability,
    pub fallback: Capability,
    pub events: Capability,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Matrix {
    pub schema_version: u8,
    pub adapters: Vec<AdapterContract>,
}

fn available() -> Capability {
    Capability {
        support: Support::Available,
        note: "",
    }
}
fn limited(note: &'static str) -> Capability {
    Capability {
        support: Support::Limited,
        note,
    }
}
fn unavailable(note: &'static str) -> Capability {
    Capability {
        support: Support::Unavailable,
        note,
    }
}

pub fn contract(provider: &Provider) -> AdapterContract {
    let native = matches!(
        provider,
        Provider::Claude | Provider::Gpt | Provider::Opencode | Provider::Cursor | Provider::Droid
    );
    AdapterContract {
        provider: provider.clone(),
        label: match provider {
            Provider::Claude => "Claude Code",
            Provider::Gpt => "Codex",
            Provider::Antigravity => "Antigravity",
            Provider::Ollama => "Ollama",
            Provider::Opencode => "OpenCode",
            Provider::Cursor => "Cursor CLI",
            Provider::Droid => "Factory Droid",
            Provider::Unleashedapi => "UnleashedAPI",
            Provider::Openaiapi => "OpenAI API",
            Provider::Anthropicapi => "Anthropic API",
            Provider::Googleapi => "Google API",
        },
        native_resume: if native {
            available()
        } else {
            unavailable("Lumen replays conversation context; it does not resume a native session.")
        },
        ask_first: if provider.is_api()
            || matches!(
                provider,
                Provider::Claude | Provider::Gpt | Provider::Opencode
            ) {
            available()
        } else {
            unavailable(
                "Per-action approvals are not integrated. Choose another permission profile.",
            )
        },
        native_skills: if matches!(provider, Provider::Claude | Provider::Gpt) {
            available()
        } else {
            limited(
                "Skills are supplied as references in context, outside the native skill runtime.",
            )
        },
        shared_tools: if *provider == Provider::Cursor {
            unavailable("Uses the existing native profile in Autopilot only. Isolated account profiles, restricted permissions and Lumen shared tools are not integrated yet.")
        } else if *provider == Provider::Droid {
            unavailable("Uses the existing native Droid profile. Isolated account profiles and Lumen shared tools are not integrated yet.")
        } else if provider.is_api() {
            limited("Lumen host tools, Moli, graph and shared MCP follow all four access profiles; native runtime parity is not implied.")
        } else if *provider == Provider::Ollama {
            limited("Lumen filters shared tools per permission profile. Model tool support varies.")
        } else {
            limited("Shared namespaces require Ask first or Autopilot. Restricted profiles use the filtered account gateway.")
        },
        input_usage: if matches!(provider, Provider::Cursor | Provider::Opencode | Provider::Droid) {
            unavailable("No input-token or context-window metadata is integrated for this adapter.")
        } else if *provider == Provider::Ollama {
            unavailable(
                "The context meter uses an estimate; this adapter does not report input tokens.",
            )
        } else {
            limited("Input tokens are shown only when reported by the provider; missing values remain estimates.")
        },
        turn_cost: if provider.is_metered_api() {
            limited("Estimated from user-confirmed model rates and reported usage; uncertain requests retain their budget reservation.")
        } else {
            unavailable("Lumen does not report a monetary cost per turn for this adapter.")
        },
        cancellation: available(),
        permission_profiles: if *provider == Provider::Cursor {
            unavailable("Autopilot only; the existing native profile owns its permissions.")
        } else if *provider == Provider::Droid {
            limited("Read only, File edits (--auto low) and Autopilot (--auto high). Droid stops at any action above the level; per-action Ask first is not integrated.")
        } else if *provider == Provider::Antigravity {
            limited("Read only, File edits and Autopilot; per-action Ask first is not integrated. In Read only the CLI's plan mode refuses its own shell commands (seen with agy 1.5.28: in print mode nobody can approve them); Lumen adds no rule of its own, so the model reads with the built-in search, list and read tools, workspace hooks aside. File edits allows every shell command.")
        } else if *provider == Provider::Ollama {
            limited("Read only, File edits and Autopilot; per-action Ask first is not integrated.")
        } else { available() },
        streaming: if provider.is_api() {
            unavailable("Buffered official JSON responses. Tool steps and usage are emitted between requests; token streaming is not implemented.")
        } else { limited("Provider events are normalized as they arrive; exact chunking and thinking output are provider-specific.") },
        input_images: if provider.is_api() || matches!(provider, Provider::Opencode | Provider::Cursor | Provider::Droid | Provider::Ollama) {
            unavailable("No native image-input payload is integrated. Text attachments and tool-produced previews remain available.")
        } else { limited("Image support depends on the selected native model and its official tool surface.") },
        subagents: if *provider == Provider::Claude {
            limited("Native subagents are available in Autopilot. Lumen declines permission requests from a subagent.")
        } else if *provider == Provider::Gpt {
            limited("Native agent behavior follows its runtime and task permissions; Lumen does not promise cross-provider parity.")
        } else if *provider == Provider::Opencode {
            limited("Native subagents may run in Autopilot. Disabled for Ask first and restricted profiles because custom agents do not inherit parent permissions.")
        } else { unavailable("No Lumen subagent tool is integrated for this adapter.") },
        native_extensions: if matches!(provider, Provider::Claude | Provider::Gpt | Provider::Opencode | Provider::Cursor | Provider::Droid) {
            limited("The native profile retains its supported instructions, commands, plugins and hooks. Proprietary cloud connectors and extension runtimes are not translated to other adapters.")
        } else { unavailable("Proprietary commands, hooks and extension runtimes are not executed by this adapter. Portable instructions and shared MCP are separate capabilities.") },
        project_configuration: match provider {
            Provider::Claude => limited("Read only and File edits run with --restricted and Ask first with --setting-sources user, so the project's .claude settings, hooks and allow rules do not apply; its CLAUDE.md files still do (Lumen passes them in Ask first). Autopilot applies the project's settings."),
            Provider::Gpt => limited("Codex loads a project's .codex/config.toml only for a project trusted in the account, and Lumen never marks one trusted. Sandbox and approvals are set for each turn and outrank project values."),
            Provider::Opencode => unavailable("OpenCode loads the project's opencode.json, MCP servers and .opencode plugins in every profile, and plugins run code when the session starts. Lumen's session rules still decide each tool call. OpenCode has no official switch that excludes them, and Lumen does not rewrite your global OpenCode configuration."),
            Provider::Antigravity => unavailable("Antigravity runs the workspace hooks in .agents/hooks.json in every profile; its CLI documents no switch that excludes them."),
            Provider::Cursor | Provider::Droid => unavailable("Uses the existing native profile, including the project's own configuration."),
            _ => available(),
        },
        model_change: limited("Selected model IDs are validated against the official catalog before a turn. No automatic substitution for a rejected explicit selection."),
        fallback: if *provider == Provider::Unleashedapi {
            limited("Uses the account’s prepaid pool. Emergency only unless enabled as an Auto peer. No automatic review worker selection.")
        } else if *provider == Provider::Opencode {
            limited("Emergency only unless enabled as an Auto peer. Auto excludes console-credit models. No automatic review worker selection.")
        } else if matches!(provider, Provider::Cursor | Provider::Droid) {
            limited("Explicit selection only. Native continuation is preferred; no automatic entry or automatic review worker selection.")
        } else if provider.is_api() {
            limited("Auto and fallback require explicit API opt-in and sufficient reserved budget. No automatic retry after observed effects or uncertain requests.")
        } else { limited("Fallback only before observed work; task difficulty and reasoning are retained. Weaker models require a decision.") },
        events: limited("Activity schema v1: text/replace, thinking, tool lifecycle, session, usage, interaction and typed failure. Unknown native events are retained conservatively; missing usage/cost is never invented."),
    }
}

#[crate::command]
pub fn adapter_capabilities() -> Matrix {
    Matrix {
        schema_version: 1,
        adapters: [
            Provider::Claude,
            Provider::Gpt,
            Provider::Antigravity,
            Provider::Ollama,
            Provider::Opencode,
            Provider::Cursor,
            Provider::Droid,
            Provider::Openaiapi,
            Provider::Anthropicapi,
            Provider::Googleapi,
            Provider::Unleashedapi,
        ]
        .iter()
        .map(contract)
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_matrix_has_explicit_limits_and_stable_wire_names() {
        let value = serde_json::to_value(adapter_capabilities()).unwrap();
        assert_eq!(value["schemaVersion"], 1);
        let adapters = value["adapters"].as_array().unwrap();
        assert_eq!(adapters.len(), 11);
        for (adapter, provider) in adapters.iter().zip([
            "claude",
            "gpt",
            "antigravity",
            "ollama",
            "opencode",
            "cursor",
            "droid",
            "openaiapi",
            "anthropicapi",
            "googleapi",
            "unleashedapi",
        ]) {
            assert_eq!(adapter["provider"], provider);
            for key in [
                "nativeResume",
                "askFirst",
                "nativeSkills",
                "sharedTools",
                "inputUsage",
                "turnCost",
                "cancellation",
                "permissionProfiles",
                "streaming",
                "inputImages",
                "subagents",
                "nativeExtensions",
                "projectConfiguration",
                "modelChange",
                "fallback",
                "events",
            ] {
                let capability = &adapter[key];
                assert!(["available", "limited", "unavailable"]
                    .contains(&capability["support"].as_str().unwrap()));
                if capability["support"] != "available" {
                    assert!(
                        !capability["note"].as_str().unwrap().is_empty(),
                        "{provider}/{key}"
                    );
                }
            }
            // Project configuration that still applies is declared, never claimed as contained.
            assert_eq!(
                adapter["projectConfiguration"]["support"],
                match provider {
                    "claude" | "gpt" => "limited",
                    "opencode" | "antigravity" | "cursor" | "droid" => "unavailable",
                    _ => "available",
                },
                "{provider}"
            );
            // Antigravity's plan mode refuses its own shell commands in Read only: declared.
            if provider == "antigravity" {
                assert!(adapter["permissionProfiles"]["note"]
                    .as_str()
                    .unwrap()
                    .contains("plan mode refuses its own shell commands"));
            }
            assert_eq!(
                adapter["turnCost"]["support"],
                if matches!(provider, "anthropicapi" | "openaiapi" | "googleapi") {
                    "limited"
                } else {
                    "unavailable"
                }
            );
        }
    }
    #[test]
    fn runtime_errors_have_stable_categories_and_quota_only_retry_times() {
        let quota = Failure::new("Your workspace is out of credits", Some(42));
        assert_eq!(quota.category, FailureCategory::Quota);
        assert_eq!(quota.retry_at, Some(42));
        assert_eq!(Failure::new("Cancelled", Some(42)).retry_at, None);
        assert_eq!(serde_json::to_value(quota).unwrap()["schemaVersion"], 1);
    }
}
