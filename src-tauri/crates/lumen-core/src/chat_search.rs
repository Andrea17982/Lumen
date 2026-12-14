use crate::{store::Store, CoreRef};
use rusqlite::params;
use serde_json::{json, Value};

#[crate::command]
fn search_chats(
    core: CoreRef<'_>,
    query: String,
    agent: String,
    since: i64,
    until: i64,
    offset: u32,
) -> Result<Vec<Value>, String> {
    if !crate::license::pro_active(&core.root) {
        return Err("Pro required".into());
    }
    search(&core.store, &query, &agent, since, until, offset)
}

fn search(
    store: &Store,
    query: &str,
    agent: &str,
    since: i64,
    until: i64,
    offset: u32,
) -> Result<Vec<Value>, String> {
    if query.len() > 512
        || agent.len() > 128
        || since >= until
        || !query.chars().any(char::is_alphanumeric)
    {
        return Err("Invalid search".into());
    }
    let phrase = format!("\"{}\"", query.trim().replace('"', "\"\""));
    store.with(|c|{
        // One connection per store. Build lazily, then keep the index in the same
        // transaction as the transcript, including rewinds and cascading deletes.
        if !c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='chat_fts')",[],|r|r.get::<_,bool>(0))? {
            c.execute_batch("PRAGMA temp_store=MEMORY")?;
            let tx=c.unchecked_transaction()?;
            tx.execute_batch("CREATE VIRTUAL TABLE temp.chat_fts USING fts5(body);
              INSERT INTO chat_fts(rowid,body) SELECT rowid,text FROM messages;
              CREATE TEMP TRIGGER chat_add AFTER INSERT ON main.messages BEGIN INSERT INTO chat_fts(rowid,body) VALUES(new.rowid,new.text); END;
              CREATE TEMP TRIGGER chat_edit AFTER UPDATE OF text ON main.messages WHEN old.text<>new.text BEGIN UPDATE chat_fts SET body=new.text WHERE rowid=new.rowid; END;
              CREATE TEMP TRIGGER chat_remove AFTER DELETE ON main.messages BEGIN DELETE FROM chat_fts WHERE rowid=old.rowid; END;")?;
            tx.commit()?;
        }
        let mut stmt=c.prepare("SELECT s.id,s.title,s.workspace,m.id,snippet(chat_fts,0,'','','…',14)
          FROM chat_fts JOIN messages m ON m.rowid=chat_fts.rowid JOIN sessions s ON s.id=m.session_id
          WHERE chat_fts MATCH ?1 AND m.created_at>=?2 AND m.created_at<?3
          AND (?4='' OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(m.activity) THEN m.activity ELSE '[]' END) a WHERE a.value->>'kind'='model'
            AND instr(a.value->>'text',?4||' · ')=1))
          ORDER BY m.created_at DESC,m.rowid DESC LIMIT 21 OFFSET ?5")?;
        let rows=stmt.query_map(params![phrase,since,until,agent,offset], |r|Ok(json!({
            "session":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?,"project":r.get::<_,String>(2)?,
            "message":r.get::<_,String>(3)?,"snippet":r.get::<_,String>(4)?
        })))?;
        rows.collect()
    })
}

#[test]
fn archive_updates_and_filters() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let run = |sql: &str| store.with(|c| c.execute_batch(sql)).unwrap();
    run(
        r#"INSERT INTO sessions(id,title,status,workspace,updated_at) VALUES('s','Chat','completed','p',1);
      INSERT INTO messages VALUES('m','s','assistant','Caffè','[{"kind":"model","text":"codex · GPT · high"}]',5);"#,
    );
    let find = |a, at, n| search(&store, "caffe", a, at, 10, n).unwrap().len();
    assert_eq!(find("codex", 0, 0), 1);
    assert_eq!(find("other", 0, 0) + find("", 6, 0) + find("", 0, 1), 0);
    run("UPDATE messages SET text='new'");
    assert_eq!(find("", 0, 0), 0);
    run("UPDATE messages SET text='caffe'");
    assert_eq!(find("", 0, 0), 1);
    run("INSERT INTO messages VALUES('n','s','user','caffe','[]',7)");
    assert_eq!(find("", 0, 0), 2);
    store.truncate_from("s", "n").unwrap();
    assert_eq!(find("", 0, 0), 1);
    run("DELETE FROM sessions");
    assert_eq!(find("", 0, 0), 0);
}
