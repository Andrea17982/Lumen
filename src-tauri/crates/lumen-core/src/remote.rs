//! Narrow remote capability boundary. No generic command name, filesystem path, provider
//! options, provider payload or delegation scope ever comes from the network.
use crate::{host::EventHub, models::*, Core, CoreRef};
use lumen_gatekeeper::{Action, Decision, RequestStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn active(core: &Core) -> bool {
    crate::license::available()
        && !core.stopping.load(std::sync::atomic::Ordering::SeqCst)
        && crate::license::pro_active(&core.root)
}

pub fn audit(
    core: &Core,
    device: &str,
    action: &str,
    session: &str,
    result: &str,
) -> Result<(), String> {
    core.store.with(|c|{
        c.execute_batch("CREATE TABLE IF NOT EXISTS remote_log(at INTEGER,device TEXT,action TEXT,session TEXT,result TEXT)")?;
        c.execute("INSERT INTO remote_log VALUES(?,?,?,?,?)",rusqlite::params![now(),device,action,session,result])?;
        c.execute("DELETE FROM remote_log WHERE rowid <= (SELECT max(rowid) FROM remote_log)-5000",[])?;
        Ok(())
    })
}

pub fn log(core: &Core) -> Result<Value, String> {
    if !core.store.with(|c| {
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='remote_log')",
            [],
            |r| r.get::<_, bool>(0),
        )
    })? {
        return Ok(json!([]));
    }
    core.store.with(|c|{
        let mut stmt=c.prepare("SELECT at,device,action,session,result FROM remote_log ORDER BY rowid DESC LIMIT 50")?;
        let rows=stmt.query_map([],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"device":r.get::<_,String>(1)?,"action":r.get::<_,String>(2)?,"session":r.get::<_,String>(3)?,"result":r.get::<_,String>(4)?})))?;
        Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
    })
}

fn project(core: &Core, id: &str) -> Result<Workspace, String> {
    core.store
        .workspaces()?
        .into_iter()
        .find(|w| w.id == id)
        .ok_or("Unknown project".into())
}

pub fn validate(core: &Core, workspace: &str, account: &str) -> Result<(), String> {
    project(core, workspace)?;
    if !matches!(
        crate::account(core, account)?.provider,
        Provider::Claude | Provider::Gpt
    ) {
        return Err("Choose Claude Code or ChatGPT".into());
    }
    Ok(())
}

pub(crate) fn scoped_session(core: &Core, workspace: &str, id: &str) -> Result<Session, String> {
    let w = project(core, workspace)?;
    let s = core.store.session(id)?;
    if s.workspace != w.folder || s.workspace_id.as_deref().is_some_and(|p| p != workspace) {
        return Err("Outside paired project".into());
    }
    Ok(s)
}

fn safe(r: &lumen_gatekeeper::ApprovalRequest, folder: &str) -> bool {
    r.can_approve
        && r.whitelist_eligible
        && r.kind == lumen_gatekeeper::RequestKind::Command
        && r.scope.provider == lumen_gatekeeper::Provider::Codex
        && r.cwd == folder
        // No diff, pager, worktree filters or fsmonitor on the remote approval path.
        && r.command.as_deref() == Some("git rev-parse --show-toplevel")
        && r.command
            .as_deref()
            .is_some_and(|c| lumen_gatekeeper::WHITELIST_COMMANDS.contains(&c))
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Operation {
    List {},
    New {},
    Read {
        chat: String,
        before: Option<String>,
    },
    Send {
        chat: String,
        text: String,
    },
    Stop {
        chat: String,
    },
    Resume {
        chat: String,
        last: String,
    },
    Decide {
        chat: String,
        request: String,
        approve: bool,
    },
}

impl Operation {
    pub fn label(&self) -> (&'static str, &str) {
        match self {
            Self::List {} => ("list", ""),
            Self::New {} => ("new", ""),
            Self::Read { chat, .. } => ("read", chat),
            Self::Send { chat, .. } => ("send", chat),
            Self::Stop { chat } => ("stop", chat),
            Self::Resume { chat, .. } => ("resume", chat),
            Self::Decide { chat, approve, .. } => {
                (if *approve { "approve" } else { "reject" }, chat)
            }
        }
    }
}

pub async fn execute(
    core: &Arc<Core>,
    events: EventHub,
    workspace: &str,
    account: &str,
    op: Operation,
) -> Result<Value, String> {
    if !active(core) {
        return Err("Pro required".into());
    }
    validate(core, workspace, account)?;
    let w = project(core, workspace)?;
    match op {
        Operation::List {} => {
            let chats=core.store.with(|c|{
                let mut stmt=c.prepare("SELECT id,title,status FROM sessions WHERE workspace=?1 AND (workspace_id IS NULL OR workspace_id=?2) ORDER BY updated_at DESC LIMIT 200")?;
                let rows=stmt.query_map([&w.folder,&w.id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?})))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
            })?;
            return Ok(json!({"project":w.name,"chats":chats}));
        }
        Operation::New {} => {
            let session = crate::create_session(CoreRef(core), Some(w.folder))?;
            return Ok(json!({"id":session.id}));
        }
        Operation::Read { .. }
        | Operation::Stop { .. }
        | Operation::Decide { .. }
        | Operation::Send { .. }
        | Operation::Resume { .. } => {}
    }
    let chat = op.label().1.to_owned();
    let session = scoped_session(core, workspace, &chat)?;
    match op {
        Operation::Read { before, .. } => {
            let messages = crate::get_messages(CoreRef(core), chat.clone(), before, Some(40))?
                .into_iter()
                .map(|m| json!({"id":m["id"],"role":m["role"],"text":m["text"]}))
                .collect::<Vec<_>>();
            let requests=crate::gatekeeper_snapshot(CoreRef(core),chat.clone())?.requests.into_iter()
              .filter(|r|r.status==RequestStatus::Pending)
              .map(|r|json!({"id":r.id,"kind":r.kind,"tool":r.tool,"command":r.command,"cwd":r.cwd,"input":r.input,"diffs":r.diffs,"canApprove":safe(&r,&w.folder),"expires":r.expires_at_ms})).collect::<Vec<_>>();
            scoped_session(core, workspace, &chat)?;
            return Ok(json!({"messages":messages,"requests":requests,"status":session.status}));
        }
        Operation::Stop { .. } => crate::cancel_run(events, CoreRef(core), chat)?,
        Operation::Decide {
            request, approve, ..
        } => {
            let item = crate::gatekeeper_snapshot(CoreRef(core), chat)?
                .requests
                .into_iter()
                .find(|r| {
                    r.id == request
                        && r.status == RequestStatus::Pending
                        && (!approve || safe(r, &w.folder))
                })
                .ok_or("No pending request")?;
            crate::gatekeeper_decide(
                CoreRef(core),
                Decision {
                    request_id: item.id,
                    scope: item.scope,
                    action: if approve {
                        Action::Approve
                    } else {
                        Action::Reject
                    },
                    note: None,
                },
            )?;
        }
        Operation::List {} | Operation::New {} => return Err("Invalid chat operation".into()),
        action @ (Operation::Send { .. } | Operation::Resume { .. }) => {
            let (text, resume) = remote_prompt(core, &session, &w, account, action)?;
            let a = crate::account(core, account)?;
            let options = RunOptions {
                mode: a.provider.id(),
                account_id: Some(a.id),
                access_mode: Some(AccessMode::ReadOnly),
                remote_project: Some(workspace.into()),
                resume_only: resume,
                ..Default::default()
            };
            crate::turns::send_message(events, CoreRef(core), chat, text, options, None).await?;
        }
    }
    Ok(json!({"ok":true}))
}

fn remote_prompt(
    core: &Core,
    session: &Session,
    w: &Workspace,
    account: &str,
    action: Operation,
) -> Result<(String, bool), String> {
    match action {
        Operation::Send { text, .. } => Ok((text, false)),
        Operation::Resume { chat, last } => {
            if session.status != "interrupted"
                || !core.store.messages(&chat)?.last().is_some_and(|m| {
                    m.id == last
                        && m.role == "assistant"
                        && crate::turns::native_of(m).is_some_and(|n| {
                            n.account == account && n.workspace == w.folder && !n.session.is_empty()
                        })
                })
            {
                return Err("Not resumable".into());
            }
            Ok(("Continue the interrupted reply from the last recorded state. Do not repeat completed actions.".into(),true))
        }
        _ => Err("Invalid prompt operation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_turn_cannot_upgrade() {
        let mut options = RunOptions {
            mode: "gpt".into(),
            access_mode: Some(AccessMode::Autopilot),
            remote_project: Some("p".into()),
            ..Default::default()
        };
        for provider in [Provider::Claude, Provider::Gpt] {
            options.mode = provider.id();
            assert_eq!(options.clone().access(), AccessMode::ReadOnly);
            let args = crate::providers::invocation_args(&provider, options.access(), None, "");
            assert!(args.contains(&if provider == Provider::Claude {
                "--restricted".into()
            } else {
                "read-only".into()
            }));
        }
        let mut value = serde_json::to_value(options).unwrap();
        value["remoteProject"] = json!("fake");
        assert!(serde_json::from_value::<RunOptions>(value)
            .unwrap()
            .remote_project
            .is_none());
    }
    #[test]
    fn rejects_scope_injection_and_unlisted_commands() {
        for value in [
            json!({"op":"send","chat":"a","text":"run","accessMode":"autopilot"}),
            json!({"op":"decide","chat":"a","request":"x","approve":true,"scope":{}}),
            json!({"op":"new","workspace":"elsewhere"}),
            json!({"op":"login_account"}),
            json!({"op":"answer_question"}),
        ] {
            assert!(serde_json::from_value::<Operation>(value).is_err());
        }
    }
}
