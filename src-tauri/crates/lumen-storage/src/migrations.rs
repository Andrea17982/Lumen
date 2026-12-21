//! Transactional, versioned SQLite schema upgrades. A newer database is never downgraded.
use rusqlite::Connection;
pub const CURRENT: u32 = 8;
fn column(c: &Connection, table: &str, name: &str) -> rusqlite::Result<bool> {
    let mut q = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = q.query_map([], |r| r.get::<_, String>(1))?;
    for row in rows {
        if row? == name {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn run(c: &mut Connection) -> Result<(), String> {
    let version: u32 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version > CURRENT {
        return Err(format!("This database uses schema {version}; update Lumen before opening it (supported: {CURRENT})"));
    }
    let tx = c.transaction().map_err(|e| e.to_string())?;
    let apply = || -> rusqlite::Result<()> {
        // Additive desktop metadata. Version 0.15 can still read and write this database.
        let existing = version > 0 || column(&tx, "sessions", "id")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS onboarding(id INTEGER PRIMARY KEY CHECK(id=1), existing INTEGER NOT NULL, setup INTEGER NOT NULL DEFAULT 0, tour INTEGER NOT NULL DEFAULT 0);")?;
        tx.execute(
            "INSERT OR IGNORE INTO onboarding(id,existing) VALUES(1,?1)",
            [existing],
        )?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL);")?;
        for next in (version + 1)..=CURRENT {
            match next {
                1 => tx.execute_batch("CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY,title TEXT NOT NULL,pinned INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL,workspace TEXT NOT NULL,updated_at INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,role TEXT NOT NULL,text TEXT NOT NULL,activity TEXT NOT NULL,created_at INTEGER NOT NULL);
                    CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id,created_at);
                    CREATE TABLE IF NOT EXISTS accounts(id TEXT PRIMARY KEY,name TEXT NOT NULL,provider TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS workspaces(id TEXT PRIMARY KEY,name TEXT NOT NULL,folder TEXT NOT NULL);")?,
                2 => {
                    for (name,sql) in [
                        ("workspace_id","ALTER TABLE sessions ADD COLUMN workspace_id TEXT REFERENCES workspaces(id)"),
                        ("access_mode","ALTER TABLE sessions ADD COLUMN access_mode TEXT NOT NULL DEFAULT 'read-only'"),
                        ("sort_order","ALTER TABLE sessions ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0"),
                    ] {
                        if !column(&tx,"sessions",name)? {
                            tx.execute_batch(sql)?;
                            if name == "sort_order" { tx.execute("UPDATE sessions SET sort_order=updated_at",[])?; }
                        }
                    }
                },
                3 => {
                    tx.execute_batch("CREATE TABLE IF NOT EXISTS work_states(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,state TEXT NOT NULL,seed TEXT);")?;
                    if !column(&tx,"work_states","seed")? { tx.execute_batch("ALTER TABLE work_states ADD COLUMN seed TEXT")?; }
                },
                4 => tx.execute_batch("CREATE TABLE host_events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,message TEXT NOT NULL,payload TEXT NOT NULL); CREATE INDEX host_events_message ON host_events(session,message,seq); CREATE TABLE message_sequences(message TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,seq INTEGER NOT NULL); CREATE TABLE quota_schedules(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,message TEXT NOT NULL); CREATE TRIGGER message_service_cleanup AFTER DELETE ON messages BEGIN DELETE FROM host_events WHERE message=old.id; DELETE FROM quota_schedules WHERE message=old.id; END;")?,
                5 => tx.execute_batch("CREATE TABLE command_receipts(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,result TEXT);")?,
                6 => tx.execute_batch("CREATE TABLE IF NOT EXISTS routines(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,text TEXT NOT NULL,options TEXT NOT NULL,every_ms INTEGER NOT NULL,next_at INTEGER NOT NULL);")?,
                7 => if !column(&tx,"routines","until_at")? { tx.execute_batch("ALTER TABLE routines ADD COLUMN until_at INTEGER")?; },
                8 => if !column(&tx,"routines","anchor")? { tx.execute_batch("ALTER TABLE routines ADD COLUMN anchor TEXT")?; },
                _ => unreachable!(),
            }
            tx.execute(
                "INSERT INTO schema_migrations(version,applied_at) VALUES(?1,unixepoch())",
                [next],
            )?;
            tx.pragma_update(None, "user_version", next)?;
        }
        // Keep startup recovery proportional to Orchestra messages after the first upgrade.
        tx.execute_batch(r#"CREATE INDEX IF NOT EXISTS messages_orchestra ON messages(session_id,created_at)
            WHERE instr(activity,'"kind":"orchestra"') > 0;
            CREATE INDEX IF NOT EXISTS sessions_list ON sessions(pinned DESC,sort_order DESC,updated_at DESC);"#)?;
        // Additive metadata. Older binaries can open the same database without dropping the queue.
        // 0.17.0 kept a message taken back to the composer as claimed=2: listed as queued but
        // never sent. It returns to the queue it was shown in.
        tx.execute_batch("CREATE TABLE IF NOT EXISTS queued_messages(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,text TEXT NOT NULL,options TEXT NOT NULL,claimed INTEGER NOT NULL DEFAULT 0); CREATE INDEX IF NOT EXISTS queued_messages_session ON queued_messages(session); UPDATE queued_messages SET claimed=0 WHERE claimed IN (1,2);")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS intelligence(id INTEGER PRIMARY KEY, data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS intelligence_budget(day INTEGER PRIMARY KEY, used INTEGER NOT NULL);")?;
        // 0.22: the user's Auto choices (`personal.rs`), global across projects.
        tx.execute_batch("CREATE TABLE IF NOT EXISTS auto_choices(id INTEGER PRIMARY KEY AUTOINCREMENT,at INTEGER NOT NULL,kind TEXT NOT NULL,tier INTEGER NOT NULL,effort INTEGER NOT NULL,recommended TEXT NOT NULL,chosen TEXT NOT NULL);")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS claude_models(account TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,fable INTEGER NOT NULL,mythos INTEGER NOT NULL);")?;
        Ok(())
    };
    apply()
        .map_err(|e| format!("Database upgrade failed; no schema changes were committed: {e}"))?;
    tx.commit().map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schema_four_upgrades_without_changing_existing_messages() {
        let mut c = Connection::open_in_memory().unwrap();
        run(&mut c).unwrap();
        c.execute_batch("DROP TABLE command_receipts; DROP TABLE routines; DELETE FROM schema_migrations WHERE version>=5; PRAGMA user_version=4; INSERT INTO sessions(id,title,status,workspace,updated_at) VALUES('saved','Existing','idle','folder',1); INSERT INTO messages VALUES('message','saved','user','Keep this','[]',1);").unwrap();
        run(&mut c).unwrap();
        assert_eq!(
            c.query_row("SELECT text FROM messages WHERE id='message'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "Keep this"
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM command_receipts", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn upgrades_are_idempotent_and_newer_versions_are_preserved() {
        let mut c = Connection::open_in_memory().unwrap();
        run(&mut c).unwrap();
        run(&mut c).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM schema_migrations", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            8
        );
        c.pragma_update(None, "user_version", 99).unwrap();
        assert!(run(&mut c).unwrap_err().contains("update Lumen"));
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            99
        );
    }
    #[test]
    fn a_failed_upgrade_rolls_back_every_step() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL); INSERT INTO schema_migrations VALUES(2,0);").unwrap();
        assert!(run(&mut c).is_err());
        assert!(!column(&c, "sessions", "workspace_id").unwrap());
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
}
