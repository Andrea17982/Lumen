//! Keep derived task state synchronized at the two conversation boundaries.
#[cfg(test)]
use crate::models::*;
#[cfg(test)]
use rusqlite::Connection;
use std::path::Path;

pub struct Store(lumen_storage::Database);
impl std::ops::Deref for Store {
    type Target = lumen_storage::Database;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        lumen_storage::Database::open(path).map(Self)
    }
    pub fn status(&self, id: &str, status: &str) -> Result<(), String> {
        self.0.status(id, status)?;
        if matches!(status, "completed" | "partial" | "error" | "interrupted") {
            crate::workstate::refresh(self, id, None)?;
        }
        Ok(())
    }
    pub fn truncate_from(&self, session: &str, message: &str) -> Result<(), String> {
        self.0.truncate_from(session, message)?;
        // The rewind is committed: a failed refresh of the derived ledger must not report it
        // as failed, which would invite the user to rewind again.
        if let Err(e) = crate::workstate::refresh(self, session, None) {
            eprintln!("Lumen: the task ledger was not refreshed after a rewind: {e}");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_match_full_replay_with_tied_timestamps_and_pending_messages() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let s = db.create("/w".into()).unwrap();
        for id in ["z", "b", "a"] {
            db.with(|c| {
                c.execute(
                    "INSERT INTO messages VALUES(?1,?2,'assistant','text','[]',1)",
                    [id, &s.id],
                )
            })
            .unwrap();
        }
        for replay in [false, true] {
            if replay {
                for id in ["new", "b", "other", "new"] {
                    db.append_event(&mut serde_json::json!({"sessionId":s.id,"messageId":id,"kind":"delta","text":"!"})).unwrap();
                }
            }
            let full = db.message_snapshots(&s.id).unwrap();
            let typed = db.messages(&s.id).unwrap();
            assert_eq!(typed.len(), if replay { 5 } else { 3 });
            assert_eq!(typed[0].id, "z");
            if replay {
                assert_eq!(typed[3].text, "!!");
            }
            for (m, v) in typed.iter().zip(&full) {
                let restored: Message = serde_json::from_value(v.clone()).unwrap();
                assert_eq!(
                    serde_json::to_value(m).unwrap(),
                    serde_json::to_value(restored).unwrap()
                );
            }
            for before in [None, Some("missing"), Some("z"), Some("a"), Some("other")] {
                for limit in [None, Some(0), Some(1), Some(20)] {
                    let mut expected = full.clone();
                    let expected =
                        lumen_models::wire::page(&mut expected, before, limit).map(|_| expected);
                    assert_eq!(db.message_page(&s.id, before, limit), expected);
                }
            }
        }
    }

    #[test]
    fn a_turn_keeps_a_rename_and_a_permission_change_made_while_it_was_prepared() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let fresh = db.create("C:/w".into()).unwrap();
        db.begin_turn(&fresh.id, "Fix the parser").unwrap();
        let fresh = db.session(&fresh.id).unwrap();
        assert_eq!(
            (fresh.title.as_str(), fresh.status.as_str()),
            ("Fix the parser", "waiting")
        );
        let mut named = db.create("C:/w".into()).unwrap();
        named.title = "Mine".into();
        db.update(&named).unwrap();
        db.set_access_mode(&named.id, AccessMode::ReadOnly).unwrap();
        db.begin_turn(&named.id, "Something else").unwrap();
        let named = db.session(&named.id).unwrap();
        assert_eq!(named.title, "Mine");
        assert_eq!(named.access_mode, AccessMode::ReadOnly);
        assert_eq!(named.status, "waiting");
    }
    #[test]
    fn persistence_and_cascade() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let s = db.create("/tmp".into()).unwrap();
        let m = Message {
            id: id(),
            role: "user".into(),
            text: "test".into(),
            activity: vec![],
        };
        db.save_message(&s.id, &m).unwrap();
        assert_eq!(db.messages(&s.id).unwrap().len(), 1);
        db.delete(&s.id).unwrap();
        assert!(db.messages(&s.id).unwrap().is_empty());
    }
    #[test]
    fn initial_submission_cannot_overwrite_an_existing_message() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let first = db.create("/tmp".into()).unwrap();
        let second = db.create("/tmp".into()).unwrap();
        let mut message = Message {
            id: id(),
            role: "user".into(),
            text: "Original request".into(),
            activity: vec![],
        };
        db.insert_message(&first.id, &message).unwrap();
        message.text = "Duplicate request".into();
        assert!(db.insert_message(&first.id, &message).is_err());
        assert!(db.insert_message(&second.id, &message).is_err());
        assert_eq!(db.messages(&first.id).unwrap()[0].text, "Original request");
        assert!(db.messages(&second.id).unwrap().is_empty());
    }
    #[test]
    fn upgrades_legacy_sessions_and_preserves_account_identity() {
        let path = std::env::temp_dir().join(format!("lumen-migration-{}.db", id()));
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,title TEXT NOT NULL,pinned INTEGER NOT NULL,status TEXT NOT NULL,workspace TEXT NOT NULL,updated_at INTEGER NOT NULL);INSERT INTO sessions VALUES('legacy','Keep me',1,'completed','old-folder',1);").unwrap();
        }
        {
            let db = Store::open(&path).unwrap();
            assert_eq!(db.session("legacy").unwrap().title, "Keep me");
            let w = db
                .add_workspace("Project".into(), "project-folder".into())
                .unwrap();
            let s = db
                .bind_workspace("legacy", Some(&w.id), "project/subfolder")
                .unwrap();
            assert_eq!(s.workspace_id.as_deref(), Some(w.id.as_str()));
            assert_eq!(s.workspace, "project/subfolder");
            let a = db.add_account("Before".into(), Provider::Gpt).unwrap();
            db.rename_account(&a.id, "After").unwrap();
            let updated = db.accounts().unwrap();
            assert_eq!(updated[0].id, a.id);
            assert_eq!(updated[0].name, "After");
        }
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod project_lifecycle_tests {
    use super::*;
    #[test]
    fn deleting_project_cascades_messages_but_keeps_moved_conversations() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let first = store
            .add_workspace("First".into(), "folder".into())
            .unwrap();
        let second = store
            .add_workspace("Second".into(), "folder".into())
            .unwrap();
        let deleted = store.create("folder".into()).unwrap();
        let kept = store.create("folder".into()).unwrap();
        for session in [&deleted, &kept] {
            store
                .bind_workspace(&session.id, Some(&first.id), "folder")
                .unwrap();
            store
                .insert_message(
                    &session.id,
                    &Message {
                        id: id(),
                        role: "user".into(),
                        text: "saved".into(),
                        activity: vec![],
                    },
                )
                .unwrap();
        }
        store.rename_workspace(&first.id, "Renamed").unwrap();
        assert!(store
            .workspaces()
            .unwrap()
            .iter()
            .any(|p| p.id == first.id && p.name == "Renamed"));
        store
            .bind_workspace(&kept.id, Some(&second.id), "folder")
            .unwrap();
        store.delete_workspace(&first.id).unwrap();
        assert!(store.session(&deleted.id).is_err());
        assert!(store.messages(&deleted.id).unwrap().is_empty());
        assert_eq!(store.messages(&kept.id).unwrap().len(), 1);
        assert_eq!(
            store.session(&kept.id).unwrap().workspace_id.as_deref(),
            Some(second.id.as_str())
        );
    }
}

#[cfg(test)]
mod service_tests {
    use super::*;
    #[test]
    fn journal_recovers_uncheckpointed_text_without_replaying_saved_events() {
        let f = crate::test_support::Fixture::new();
        let store = Store::open(&f.root.join("lumen.db")).unwrap();
        let session = store.create(f.root.to_string_lossy().into()).unwrap();
        let m = Message {
            id: id(),
            role: "assistant".into(),
            text: "saved ".into(),
            activity: vec![],
        };
        store.save_message(&session.id, &m).unwrap();
        let event = |kind: &str, text: &str| serde_json::json!({"sessionId":session.id,"messageId":m.id,"kind":kind,"text":text});
        let mut e = event("delta", "partial");
        let mut session_event = serde_json::json!({"sessionId":session.id,"messageId":"","kind":"done","text":"completed"});
        store.append_event(&mut session_event).unwrap();
        assert_eq!(store.messages(&session.id).unwrap().len(), 1);
        store.append_event(&mut e).unwrap();
        assert!(e["seq"].as_i64().unwrap() > 0);
        let rows = store.message_snapshots(&session.id).unwrap();
        assert_eq!(rows[0]["text"], "saved partial");
        assert_eq!(rows[0]["eventSeq"], e["seq"]);
        let recovered = store.messages(&session.id).unwrap().remove(0);
        store.save_message(&session.id, &recovered).unwrap();
        assert_eq!(
            store.messages(&session.id).unwrap()[0].text,
            "saved partial"
        );
        let mut e = event("delta", " again");
        store.append_event(&mut e).unwrap();
        assert_eq!(
            store.messages(&session.id).unwrap()[0].text,
            "saved partial again"
        );
        assert_eq!(
            store
                .with(
                    |c| c.query_row("SELECT count(*) FROM host_events", [], |r| r
                        .get::<_, i64>(0))
                )
                .unwrap(),
            1
        );
        let reopen = Store::open(&f.root.join("lumen.db")).unwrap();
        assert_eq!(
            reopen.messages(&session.id).unwrap()[0].text,
            "saved partial again"
        );
    }
    #[tokio::test]
    async fn worker_output_survives_other_worker_checkpoints_and_crash_recovery() {
        let f = crate::test_support::Fixture::new();
        let session = f
            .core
            .store
            .create(f.root.to_string_lossy().into())
            .unwrap();
        let state = serde_json::json!({"stage":"running","workspace":session.workspace,"subtasks":[{"id":"first","status":"running"},{"id":"second","status":"running"}]});
        let mut m = Message {
            id: id(),
            role: "assistant".into(),
            text: "".into(),
            activity: vec![Activity {
                kind: "orchestra".into(),
                text: state.to_string(),
            }],
        };
        f.core.store.save_message(&session.id, &m).unwrap();
        let saved = f.core.store.orchestra_messages().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].1.id, m.id);
        let mut event = serde_json::json!({"sessionId":session.id,"messageId":m.id,"kind":"orchestra-delta","text":serde_json::json!({"id":"second","kind":"delta","text":"partial worker result"}).to_string()});
        f.core.store.append_event(&mut event).unwrap();
        let mut state = state;
        state["subtasks"][0]["status"] = serde_json::json!("done");
        m.activity[0].text = state.to_string();
        f.core.store.save_message(&session.id, &m).unwrap();
        f.core.store.save_message(&session.id, &m).unwrap();
        let rows = f.core.store.message_snapshots(&session.id).unwrap();
        assert_eq!(rows[0]["live"]["second"], "partial worker result");
        assert_eq!(
            f.core
                .store
                .with(
                    |c| c.query_row("SELECT count(*) FROM host_events", [], |r| r
                        .get::<_, i64>(0))
                )
                .unwrap(),
            1
        );
        crate::orchestra::recover(&f.core);
        let recovered = f.core.store.messages(&session.id).unwrap();
        let state: serde_json::Value =
            serde_json::from_str(&recovered[0].activity[0].text).unwrap();
        assert_eq!(state["subtasks"][1]["status"], "interrupted");
        assert!(state["subtasks"][1]["output"]
            .as_str()
            .unwrap()
            .contains("partial worker result"));
        assert_eq!(
            f.core
                .store
                .with(
                    |c| c.query_row("SELECT count(*) FROM host_events", [], |r| r
                        .get::<_, i64>(0))
                )
                .unwrap(),
            0
        );
    }
    #[tokio::test]
    async fn command_boundary_rejects_missing_typed_arguments_and_unknown_commands() {
        let f = crate::test_support::Fixture::new();
        let app = crate::host::EventHub::default();
        assert!(crate::dispatch(
            app.clone(),
            &f.core,
            "delete_session",
            serde_json::json!({})
        )
        .await
        .unwrap_err()
        .contains("id"));
        assert!(
            crate::dispatch(app, &f.core, "not_a_command", serde_json::json!({}))
                .await
                .is_err()
        );
    }
}
