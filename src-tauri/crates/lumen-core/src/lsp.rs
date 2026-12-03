//! Persistent, read-only language servers for precise navigation.
//!
//! The code graph is pattern-based: it can miss aliases, trait implementations and
//! macro-generated code. These tools ask the language server the project already uses for
//! diagnostics, so a reference list is exact and a definition points at the real item.
//!
//! The pool lives in the process that serves `lumen_graph` (the read-only MCP helper, or the
//! daemon for its own API/Ollama loops). It is bounded, starts lazily, and never writes:
//! `workspace/applyEdit` is refused by the shared diagnostics callback, paths are jailed to
//! the workspace, and a server is killed with its process tree when it goes idle or fails.

use crate::diagnostics::{
    callback, language, project_root, read, servers, write, Input, Output, Server,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

const IDLE: Duration = Duration::from_secs(600);
const MAX_TOTAL: usize = 4;
const MAX_PER_ROOT: usize = 2;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_RESULTS: usize = 200;
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
const INIT_TIMEOUT: Duration = Duration::from_secs(30);

type Site = (String, u64, u64, u64, u64);

struct Job {
    root: PathBuf,
    file: String,
    tool: &'static str,
    args: Value,
    reply: SyncSender<Result<String, String>>,
}

static WORKER: OnceLock<tokio::sync::mpsc::UnboundedSender<Job>> = OnceLock::new();

/// Runs one navigation query. Safe to call from a synchronous MCP loop; the daemon wraps it
/// in `spawn_blocking` so a slow server never stalls the async runtime.
pub(crate) fn query(
    root: &Path,
    file: &str,
    tool: &'static str,
    args: &Value,
) -> Result<String, String> {
    let sender = WORKER.get_or_init(spawn_worker);
    let (reply, result) = sync_channel(1);
    sender
        .send(Job {
            root: root.to_path_buf(),
            file: file.to_string(),
            tool,
            args: args.clone(),
            reply,
        })
        .map_err(|_| "The language server pool is not available".to_string())?;
    result
        .recv()
        .map_err(|_| "The language server pool did not answer".to_string())?
}

fn spawn_worker() -> tokio::sync::mpsc::UnboundedSender<Job> {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<Job>();
    let _ = std::thread::Builder::new()
        .name("lumen-lsp".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                let mut pool = Pool::default();
                loop {
                    match tokio::time::timeout(IDLE, receiver.recv()).await {
                        Ok(Some(job)) => {
                            let result = pool.run(&job.root, &job.file, job.tool, &job.args).await;
                            let _ = job.reply.send(result);
                        }
                        Ok(None) => break,
                        Err(_) => pool.clear(),
                    }
                }
            });
        });
    sender
}

struct Document {
    uri: String,
    version: i64,
    len: u64,
    modified: Option<SystemTime>,
}

struct Session {
    server: Server,
    project: PathBuf,
    child: Option<crate::proc::ServiceChild>,
    output: Output,
    incoming: tokio::sync::mpsc::Receiver<Result<Value, String>>,
    reader: tokio::task::JoinHandle<()>,
    next_id: u64,
    documents: HashMap<PathBuf, Document>,
    last_used: Instant,
    dead: bool,
    ready: bool,
    retryable: bool,
}

impl Session {
    async fn start(server: Server, project: PathBuf) -> Result<Self, String> {
        if server.address.is_some() {
            return Err(format!(
                "{} uses a TCP language server; precise navigation needs stdio",
                server.name
            ));
        }
        let exe = which::which(&server.command).map_err(|_| {
            format!(
                "{} is not installed ({}); no automatic installation was attempted",
                server.name, server.command
            )
        })?;
        let mut command = crate::proc::command(exe);
        command
            .args(&server.args)
            .current_dir(&project)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = crate::proc::ServiceChild::spawn(command)
            .map_err(|e| format!("Cannot start {}: {e}", server.name))?;
        let input = child
            .stdout
            .take()
            .ok_or_else(|| format!("{} has no stdout", server.name))?;
        let output = child
            .stdin
            .take()
            .ok_or_else(|| format!("{} has no stdin", server.name))?;
        let input: Input = tokio::io::BufReader::new(Box::new(input));
        let output: Output = Box::new(output);
        let (sender, incoming) = tokio::sync::mpsc::channel(64);
        let reader = tokio::spawn(async move {
            let mut input = input;
            loop {
                match read(&mut input).await {
                    Ok(value) => {
                        if sender.send(Ok(value)).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error)).await;
                        break;
                    }
                }
            }
        });
        let mut session = Self {
            server,
            project,
            child: Some(child),
            output,
            incoming,
            reader,
            next_id: 2,
            documents: HashMap::new(),
            last_used: Instant::now(),
            dead: false,
            ready: false,
            retryable: false,
        };
        session.initialize().await?;
        Ok(session)
    }

    async fn initialize(&mut self) -> Result<(), String> {
        let uri = reqwest::Url::from_directory_path(&self.project)
            .map_err(|_| "Invalid project URI")?
            .to_string();
        let name = self.server.name.clone();
        write(
            &mut self.output,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "processId":std::process::id(),
                "rootUri":uri,
                "workspaceFolders":[{"uri":uri,"name":"Lumen project"}],
                "clientInfo":{"name":"Lumen","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{
                    "workspace":{"workspaceFolders":true,"configuration":false,"applyEdit":false},
                    "window":{"workDoneProgress":true},
                    "textDocument":{
                        "synchronization":{"didSave":false},
                        "references":{},
                        "definition":{},
                        "hover":{}
                    }
                },
                "initializationOptions":self.server.initialization_options
            }}),
        )
        .await?;
        let deadline = tokio::time::Instant::now()
            + INIT_TIMEOUT.min(Duration::from_secs(
                self.server.timeout_seconds.clamp(1, 30),
            ));
        loop {
            let message = self.next(deadline).await?;
            if message["id"] == 1 && message.get("method").is_none() {
                if message.get("error").is_some() {
                    return Err(format!(
                        "{name} rejected initialization: {}",
                        message["error"]["message"]
                            .as_str()
                            .unwrap_or("unknown protocol error")
                    ));
                }
                break;
            }
            if message.get("method").is_some() {
                callback(
                    &mut self.output,
                    &message,
                    &self.server.initialization_options,
                )
                .await?;
            }
        }
        write(
            &mut self.output,
            json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        )
        .await
    }

    async fn next(&mut self, deadline: tokio::time::Instant) -> Result<Value, String> {
        match tokio::time::timeout_at(deadline, self.incoming.recv()).await {
            Ok(Some(Ok(message))) => {
                #[cfg(test)]
                if std::env::var_os("LUMEN_LSP_TRACE").is_some() {
                    eprintln!("LSP <- {}", message);
                }
                Ok(message)
            }
            Ok(Some(Err(error))) => {
                self.dead = true;
                Err(format!("{}: {error}", self.server.name))
            }
            Ok(None) => {
                self.dead = true;
                Err(format!("{} closed the connection", self.server.name))
            }
            Err(_) => {
                self.dead = true;
                Err(format!("{} did not answer in time", self.server.name))
            }
        }
    }

    async fn drain(&mut self) {
        loop {
            match self.incoming.try_recv() {
                Ok(Ok(message)) => {
                    if message.get("method").is_some() {
                        let _ = callback(
                            &mut self.output,
                            &message,
                            &self.server.initialization_options,
                        )
                        .await;
                    }
                }
                Ok(Err(_)) | Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    self.dead = true;
                    break;
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
            }
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.drain().await;
        if self.dead {
            return Err(format!(
                "{} closed the connection or stopped answering",
                self.server.name
            ));
        }
        self.retryable = false;
        let id = self.next_id;
        self.next_id += 1;
        write(
            &mut self.output,
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
        )
        .await?;
        let deadline = tokio::time::Instant::now() + QUERY_TIMEOUT;
        loop {
            let message = self.next(deadline).await?;
            if message.get("method").is_some() {
                callback(
                    &mut self.output,
                    &message,
                    &self.server.initialization_options,
                )
                .await?;
                continue;
            }
            if message["id"].as_u64() != Some(id) {
                continue;
            }
            if message.get("error").is_some() {
                let code = message["error"]["code"].as_i64().unwrap_or(0);
                self.retryable = [-32800, -32801, -32802].contains(&code);
                return Err(format!(
                    "{}: {}",
                    self.server.name,
                    message["error"]["message"]
                        .as_str()
                        .unwrap_or("protocol error")
                ));
            }
            return Ok(message["result"].clone());
        }
    }

    async fn ensure_open(&mut self, path: &Path) -> Result<(), String> {
        let metadata = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if metadata.len() > MAX_FILE_BYTES {
            return Err(format!(
                "{} is larger than {} KB",
                path.display(),
                MAX_FILE_BYTES / 1024
            ));
        }
        let stamp = (metadata.len(), metadata.modified().ok());
        if let Some(document) = self.documents.get_mut(path) {
            if (document.len, document.modified) == stamp {
                return Ok(());
            }
            let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            document.version += 1;
            document.len = stamp.0;
            document.modified = stamp.1;
            let version = document.version;
            let uri = document.uri.clone();
            return write(
                &mut self.output,
                json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
                    "textDocument":{"uri":uri,"version":version},
                    "contentChanges":[{"text":text}]
                }}),
            )
            .await;
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let uri = reqwest::Url::from_file_path(path)
            .map_err(|_| "Invalid document URI")?
            .to_string();
        write(
            &mut self.output,
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{
                "textDocument":{
                    "uri":uri,
                    "languageId":language(path),
                    "version":1,
                    "text":text
                }
            }}),
        )
        .await?;
        self.documents.insert(
            path.to_path_buf(),
            Document {
                uri,
                version: 1,
                len: stamp.0,
                modified: stamp.1,
            },
        );
        Ok(())
    }

    fn uri(&self, path: &Path) -> Result<String, String> {
        if let Some(document) = self.documents.get(path) {
            return Ok(document.uri.clone());
        }
        reqwest::Url::from_file_path(path)
            .map(|url| url.to_string())
            .map_err(|_| "Invalid document URI".into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.reader.abort();
        // Dropping the ServiceChild closes its Job Object (Windows) or process group (Unix).
        self.child.take();
    }
}

#[derive(Default)]
struct Pool {
    sessions: Vec<Session>,
}

impl Pool {
    fn clear(&mut self) {
        self.sessions.clear();
    }

    async fn run(
        &mut self,
        root: &Path,
        file: &str,
        tool: &'static str,
        args: &Value,
    ) -> Result<String, String> {
        let path = crate::context::jail(root, file)?;
        let (line, character) = position(&path, args)?;
        let (name, project) = self.target(root, &path)?;
        let index = self.session_index(&name, &project);
        let index = match index {
            Some(index) => index,
            None => {
                self.make_room(&name, &project);
                let server = servers(root)?
                    .into_iter()
                    .find(|server| server.name == name)
                    .ok_or_else(|| {
                        format!("No language server is configured for {}", path.display())
                    })?;
                let session = Session::start(server, project).await?;
                self.sessions.push(session);
                self.sessions.len() - 1
            }
        };
        let session = &mut self.sessions[index];
        session.last_used = Instant::now();
        session.ensure_open(&path).await?;
        let uri = session.uri(&path)?;
        let document = json!({"uri":uri});
        let at = json!({"line":line,"character":character});
        let (method, params) = match tool {
            "references" => (
                "textDocument/references",
                json!({"textDocument":document,"position":at,"context":{"includeDeclaration":true}}),
            ),
            "definition" => (
                "textDocument/definition",
                json!({"textDocument":document,"position":at}),
            ),
            "hover" => (
                "textDocument/hover",
                json!({"textDocument":document,"position":at}),
            ),
            other => return Err(format!("Unknown language-server tool `{other}`")),
        };
        // A cold rust-analyzer answers with null or an empty list until its crate graph is
        // loaded. A definition probe tells a genuinely unused symbol (it resolves) from a
        // server that is still indexing (it does not). Never return a cold empty list as
        // "no references".
        let started = tokio::time::Instant::now();
        let deadline = started
            + if tool == "references" {
                Duration::from_secs(30)
            } else {
                Duration::from_secs(10)
            };
        let retrying = session
            .server
            .command
            .to_lowercase()
            .contains("rust-analyzer");
        let probe = json!({
            "textDocument": params["textDocument"].clone(),
            "position": params["position"].clone()
        });
        let mut failure = None;
        let result = loop {
            let result = match session.request(method, params.clone()).await {
                Ok(result) => result,
                Err(error) => {
                    if session.dead {
                        failure = Some(error);
                        break Value::Null;
                    }
                    if session.retryable && retrying && tokio::time::Instant::now() < deadline {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        continue;
                    }
                    return Err(error);
                }
            };
            let empty = match tool {
                "references" | "definition" => {
                    result.is_null() || result.as_array().is_some_and(Vec::is_empty)
                }
                _ => result.is_null() || result["contents"].is_null(),
            };
            if !empty || !retrying || session.ready {
                session.ready = true;
                break result;
            }
            if tool == "references" {
                match session
                    .request("textDocument/definition", probe.clone())
                    .await
                {
                    Ok(found)
                        if !found.is_null() && !found.as_array().is_some_and(Vec::is_empty) =>
                    {
                        // The server knows this symbol: the empty reference list is real.
                        session.ready = true;
                        break result;
                    }
                    Ok(_) | Err(_) => {}
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!(
                    "{} is still indexing the project; retry, or use the pattern graph now",
                    session.server.name
                ));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        if let Some(error) = failure {
            self.sessions.remove(index);
            return Err(error);
        }
        let label = session.server.name.clone();
        if session.dead {
            self.sessions.remove(index);
        }
        format_result(tool, &label, root, &result)
    }

    fn target(&self, root: &Path, path: &Path) -> Result<(String, PathBuf), String> {
        let configured = servers(root)?;
        let server = configured
            .iter()
            .find(|server| {
                server.extensions.iter().any(|extension| {
                    path.extension()
                        .and_then(|value| value.to_str())
                        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
                })
            })
            .ok_or_else(|| {
                format!(
                    "No language server is configured for {}",
                    path.extension()
                        .and_then(|value| value.to_str())
                        .unwrap_or("this file")
                )
            })?;
        Ok((server.name.clone(), project_root(root, path)))
    }

    fn session_index(&self, name: &str, project: &Path) -> Option<usize> {
        self.sessions
            .iter()
            .position(|session| session.server.name == name && session.project == project)
    }

    fn make_room(&mut self, name: &str, project: &Path) {
        let per_root = self
            .sessions
            .iter()
            .filter(|session| session.project == project)
            .count();
        let mut excess = self.sessions.len().saturating_sub(MAX_TOTAL - 1);
        if per_root >= MAX_PER_ROOT {
            excess = excess.max(per_root - MAX_PER_ROOT + 1);
        }
        for _ in 0..excess {
            let candidate = self
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, session)| !(session.server.name == name && session.project == project))
                .min_by_key(|(_, session)| session.last_used)
                .map(|(index, _)| index);
            if let Some(index) = candidate {
                self.sessions.remove(index);
            } else {
                break;
            }
        }
    }
}

fn word_index(line: &str, name: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let needle = name.as_bytes();
    if needle.is_empty() {
        return None;
    }
    let boundary = |byte: u8| !(byte.is_ascii_alphanumeric() || byte == b'_');
    let mut start = 0;
    while let Some(found) = line[start..].find(name) {
        let index = start + found;
        let before = index.checked_sub(1).map(|at| bytes[at]);
        let after = bytes.get(index + needle.len()).copied();
        if before.is_none_or(boundary) && after.is_none_or(boundary) {
            return Some(index);
        }
        start = index + needle.len();
    }
    None
}

fn position(path: &Path, args: &Value) -> Result<(u64, u64), String> {
    let symbol = args["symbol"]
        .as_str()
        .or_else(|| args["name"].as_str())
        .filter(|value| !value.trim().is_empty());
    if let Some(line) = args["line"].as_u64() {
        let column = match args["column"].as_u64() {
            Some(column) => column.max(1),
            None => {
                let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                let content = text
                    .lines()
                    .nth(line.saturating_sub(1) as usize)
                    .ok_or_else(|| format!("{} has no line {line}", path.display()))?;
                match symbol.and_then(|name| word_index(content, name)) {
                    Some(byte) => {
                        content[..byte].chars().map(char::len_utf16).sum::<usize>() as u64 + 1
                    }
                    None => {
                        if let Some(name) = symbol {
                            return Err(format!(
                                "`{name}` is not on line {line} of {}; pass the exact `column`",
                                path.display()
                            ));
                        }
                        1
                    }
                }
            }
        };
        return Ok((line.saturating_sub(1), column - 1));
    }
    let name = symbol.ok_or("Pass `line` and `column`, or `symbol` to locate it in the file")?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    for (line, content) in text.lines().enumerate() {
        if let Some(byte) = word_index(content, name) {
            let character: usize = content[..byte].chars().map(char::len_utf16).sum();
            return Ok((line as u64, character as u64));
        }
    }
    Err(format!(
        "`{name}` is not in {}; pass the exact `line` and `column`",
        path.display()
    ))
}

fn relative(root: &Path, uri: &str) -> Option<String> {
    let path = reqwest::Url::parse(uri).ok()?.to_file_path().ok()?;
    let canonical = dunce::canonicalize(&path).unwrap_or(path);
    let root = dunce::canonicalize(root).ok()?;
    let relative = canonical.strip_prefix(&root).ok()?;
    Some(relative.to_string_lossy().replace('\\', "/"))
}

fn source_line(root: &Path, file: &str, line: u64) -> Option<String> {
    let path = root.join(file);
    let text = std::fs::read_to_string(path).ok()?;
    let content = text.lines().nth(line as usize)?;
    Some(content.trim().chars().take(160).collect())
}

fn locations(root: &Path, result: &Value) -> (Vec<Site>, usize) {
    let items: Vec<&Value> = match result {
        Value::Array(items) => items.iter().collect(),
        Value::Object(_) => vec![result],
        _ => vec![],
    };
    let mut seen = std::collections::HashSet::new();
    let mut rows = vec![];
    let mut outside = 0;
    for item in items {
        let Some(file) = item["uri"]
            .as_str()
            .or_else(|| item["targetUri"].as_str())
            .and_then(|uri| relative(root, uri))
        else {
            outside += 1;
            continue;
        };
        let range = if item.get("range").is_some() {
            &item["range"]
        } else if item.get("targetSelectionRange").is_some() {
            &item["targetSelectionRange"]
        } else {
            &item["targetRange"]
        };
        let start = &range["start"];
        let end = &range["end"];
        let row = (
            file,
            start["line"].as_u64().unwrap_or(0),
            start["character"].as_u64().unwrap_or(0),
            end["line"].as_u64().unwrap_or(0),
            end["character"].as_u64().unwrap_or(0),
        );
        if seen.insert(row.clone()) {
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    (rows, outside)
}

fn format_result(tool: &str, label: &str, root: &Path, result: &Value) -> Result<String, String> {
    match tool {
        "references" | "definition" => {
            let (rows, outside) = locations(root, result);
            let kind = if tool == "references" {
                "references"
            } else {
                "definition"
            };
            let mut text = if rows.is_empty() {
                format!("LSP {kind} ({label}): 0 results at this position.")
            } else {
                let files = rows
                    .iter()
                    .map(|row| &row.0)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                format!(
                    "LSP {kind} ({label}): {} site{} in {} file{}\n",
                    rows.len(),
                    if rows.len() == 1 { "" } else { "s" },
                    files,
                    if files == 1 { "" } else { "s" }
                )
            };
            for (file, line, character, end_line, end_character) in rows.iter().take(MAX_RESULTS) {
                text.push_str(&format!(
                    "{}:{}:{}-{}:{}",
                    file,
                    line + 1,
                    character + 1,
                    end_line + 1,
                    end_character + 1
                ));
                if let Some(source) = source_line(root, file, *line) {
                    text.push_str("  ");
                    text.push_str(&source);
                }
                text.push('\n');
            }
            if rows.len() > MAX_RESULTS {
                text.push_str(&format!("… {} more omitted\n", rows.len() - MAX_RESULTS));
            }
            if outside > 0 {
                text.push_str(&format!(
                    "{outside} result{} outside the project omitted\n",
                    if outside == 1 { "" } else { "s" }
                ));
            }
            Ok(text)
        }
        "hover" => {
            let text = hover_text(&result["contents"]);
            if text.trim().is_empty() {
                return Ok(format!(
                    "LSP hover ({label}): no information at this position."
                ));
            }
            Ok(format!(
                "LSP hover ({label}):\n{}",
                text.trim().chars().take(4000).collect::<String>()
            ))
        }
        _ => Err(format!("Unknown language-server tool `{tool}`")),
    }
}

fn hover_text(contents: &Value) -> String {
    match contents {
        Value::String(text) => text.clone(),
        Value::Object(object) => object["value"].as_str().unwrap_or("").to_string(),
        Value::Array(items) => items
            .iter()
            .map(hover_text)
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncRead, AsyncWrite};

    fn boxed(stream: tokio::io::DuplexStream) -> (Input, Output) {
        let (read, write) = tokio::io::split(stream);
        (
            tokio::io::BufReader::new(Box::new(read) as Box<dyn AsyncRead + Send + Unpin>),
            Box::new(write) as Box<dyn AsyncWrite + Send + Unpin>,
        )
    }

    fn server(name: &str) -> Server {
        Server {
            name: name.into(),
            command: "missing-language-server".into(),
            extensions: vec!["rs".into()],
            timeout_seconds: 5,
            ..Default::default()
        }
    }

    async fn fake(mut input: Input, mut output: Output, refs: Value, apply_edit: bool) {
        loop {
            let Ok(message) = read(&mut input).await else {
                break;
            };
            let method = message["method"].as_str().unwrap_or("");
            match method {
                "initialize" => {
                    write(
                        &mut output,
                        json!({"jsonrpc":"2.0","id":message["id"],"result":{"capabilities":{
                            "referencesProvider":true,"definitionProvider":true,"hoverProvider":true
                        }}}),
                    )
                    .await
                    .unwrap();
                }
                "initialized" => {}
                "textDocument/references" => {
                    if apply_edit {
                        write(
                            &mut output,
                            json!({"jsonrpc":"2.0","id":77,"method":"workspace/applyEdit","params":{
                                "edit":{"changes":{}}
                            }}),
                        )
                        .await
                        .unwrap();
                        let reply = read(&mut input).await.unwrap();
                        assert_eq!(reply["id"], 77);
                        assert_eq!(reply["result"]["applied"], false);
                    }
                    write(
                        &mut output,
                        json!({"jsonrpc":"2.0","id":message["id"],"result":refs}),
                    )
                    .await
                    .unwrap();
                }
                "shutdown" => {
                    write(
                        &mut output,
                        json!({"jsonrpc":"2.0","id":message["id"],"result":null}),
                    )
                    .await
                    .unwrap();
                }
                "exit" => break,
                _ => {}
            }
        }
    }

    async fn session(root: &Path, refs: Value, apply_edit: bool) -> Session {
        let (client, remote) = tokio::io::duplex(64 * 1024);
        let (input, output) = boxed(client);
        let (fake_input, fake_output) = boxed(remote);
        tokio::spawn(fake(fake_input, fake_output, refs, apply_edit));
        let mut session = Session {
            server: server("Fake"),
            project: root.into(),
            child: None,
            output,
            incoming: tokio::sync::mpsc::channel(8).1,
            reader: tokio::spawn(async {}),
            next_id: 2,
            documents: HashMap::new(),
            last_used: Instant::now(),
            dead: false,
            ready: false,
            retryable: false,
        };
        // Replace the empty reader with a real one over the client side.
        session.reader.abort();
        let (sender, incoming) = tokio::sync::mpsc::channel(8);
        session.incoming = incoming;
        session.reader = tokio::spawn(async move {
            let mut input = input;
            loop {
                match read(&mut input).await {
                    Ok(value) => {
                        if sender.send(Ok(value)).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error)).await;
                        break;
                    }
                }
            }
        });
        session.initialize().await.unwrap();
        session
    }

    #[tokio::test]
    #[ignore = "uses the installed rust-analyzer; opt-in live LSP check"]
    async fn installed_rust_analyzer_answers_references() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::create_dir_all(fixture.root.join("src")).unwrap();
        std::fs::write(
            fixture.root.join("Cargo.toml"),
            "[package]\nname=\"lumen_lsp_nav\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(
            fixture.root.join("src/lib.rs"),
            "pub fn answer() -> u8 { 42 }\npub fn first() -> u8 { answer() }\npub fn second() -> u8 { answer() }\n",
        )
        .unwrap();
        let root = dunce::canonicalize(&fixture.root).unwrap();
        let mut pool = Pool::default();
        let text = pool
            .run(
                &root,
                "src/lib.rs",
                "references",
                &json!({"symbol":"answer"}),
            )
            .await
            .unwrap();
        eprintln!("{text}");
        assert!(text.contains("3 sites"), "{text}");
        assert!(text.contains("src/lib.rs:1:8"), "{text}");
    }

    #[tokio::test]
    async fn references_are_exact_and_read_only() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(
            fixture.root.join("a.rs"),
            "fn answer() {}\nfn main() { answer(); }\n",
        )
        .unwrap();
        let uri = reqwest::Url::from_file_path(fixture.root.join("a.rs"))
            .unwrap()
            .to_string();
        let refs = json!([
            {"uri":uri,"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":9}}},
            {"uri":uri,"range":{"start":{"line":1,"character":12},"end":{"line":1,"character":18}}}
        ]);
        let root = dunce::canonicalize(&fixture.root).unwrap();
        let mut session = session(&root, refs, true).await;
        session.ensure_open(&root.join("a.rs")).await.unwrap();
        let result = session
            .request(
                "textDocument/references",
                json!({"textDocument":{"uri":session.uri(&root.join("a.rs")).unwrap()},"position":{"line":0,"character":3},"context":{"includeDeclaration":true}}),
            )
            .await
            .unwrap();
        let text = format_result("references", "Fake", &root, &result).unwrap();
        assert!(
            text.contains("LSP references (Fake): 2 sites in 1 file"),
            "{text}"
        );
        assert!(text.contains("a.rs:1:4-1:10"), "{text}");
        assert!(text.contains("a.rs:2:13-2:19"), "{text}");
    }

    #[test]
    fn positions_are_utf16_and_need_a_word_boundary() {
        let fixture = crate::test_support::Fixture::new();
        let path = fixture.root.join("a.rs");
        std::fs::write(&path, "let s = \"é\"; foo();\nlet bar = foo;\n").unwrap();
        let (line, character) = position(&path, &json!({"symbol":"foo"})).unwrap();
        assert_eq!((line, character), (0, 13));
        let (line, character) = position(&path, &json!({"symbol":"bar"})).unwrap();
        assert_eq!((line, character), (1, 4));
        let (line, character) = position(&path, &json!({"line":2,"symbol":"foo"})).unwrap();
        assert_eq!((line, character), (1, 10));
        assert!(position(&path, &json!({"line":1,"symbol":"bar"})).is_err());
        assert!(position(&path, &json!({"symbol":"oo"})).is_err());
    }

    #[test]
    fn a_file_outside_the_workspace_is_rejected() {
        let fixture = crate::test_support::Fixture::new();
        let outside = std::env::temp_dir().join(format!("lumen-outside-{}.rs", std::process::id()));
        std::fs::write(&outside, "fn x() {}\n").unwrap();
        let error = crate::context::jail(&fixture.root, &outside.to_string_lossy()).unwrap_err();
        assert!(error.contains("outside the project folder"), "{error}");
        let _ = std::fs::remove_file(outside);
    }

    #[tokio::test]
    async fn a_missing_server_is_an_explicit_error() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::create_dir_all(fixture.root.join(".lumen")).unwrap();
        std::fs::write(
            fixture.root.join(".lumen/diagnostics.json"),
            r#"{"servers":[{"name":"Missing","command":"lumen-language-server-that-does-not-exist","extensions":["rs"]}]}"#,
        )
        .unwrap();
        std::fs::write(fixture.root.join("a.rs"), "fn answer() {}\n").unwrap();
        let error = Session::start(
            server("Missing"),
            dunce::canonicalize(&fixture.root).unwrap(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("is not installed"), "{error}");
    }

    #[tokio::test]
    async fn a_crashed_server_is_reported_and_never_looks_empty() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(fixture.root.join("a.rs"), "fn answer() {}\n").unwrap();
        let (client, remote) = tokio::io::duplex(1024);
        let (input, output) = boxed(client);
        let (mut fake_input, mut fake_output) = boxed(remote);
        let root = dunce::canonicalize(&fixture.root).unwrap();
        let mut session = Session {
            server: server("Fake"),
            project: root.clone(),
            child: None,
            output,
            incoming: tokio::sync::mpsc::channel(1).1,
            reader: tokio::spawn(async {}),
            next_id: 2,
            documents: HashMap::new(),
            last_used: Instant::now(),
            dead: false,
            ready: false,
            retryable: false,
        };
        session.reader.abort();
        let (sender, incoming) = tokio::sync::mpsc::channel(8);
        session.incoming = incoming;
        session.reader = tokio::spawn(async move {
            let mut input = input;
            loop {
                match read(&mut input).await {
                    Ok(value) => {
                        if sender.send(Ok(value)).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error)).await;
                        break;
                    }
                }
            }
        });
        // Answer initialization, then close both halves so the client sees a crash.
        let fake = tokio::spawn(async move {
            let init = read(&mut fake_input).await.unwrap();
            write(
                &mut fake_output,
                json!({"jsonrpc":"2.0","id":init["id"],"result":{"capabilities":{}}}),
            )
            .await
            .unwrap();
            let _ = read(&mut fake_input).await.unwrap(); // initialized
        });
        session.initialize().await.unwrap();
        fake.await.unwrap();
        let error = session
            .request("textDocument/references", json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("closed the connection"), "{error}");
        assert!(session.dead);
    }

    #[tokio::test]
    async fn make_room_respects_both_caps() {
        let fixture = crate::test_support::Fixture::new();
        let root = fixture.root.clone();
        let other = fixture.directory("other");
        let make = |name: &str, project: &Path, age: u64| Session {
            server: server(name),
            project: project.into(),
            child: None,
            output: Box::new(tokio::io::sink()),
            incoming: tokio::sync::mpsc::channel(1).1,
            reader: tokio::spawn(async {}),
            next_id: 2,
            documents: HashMap::new(),
            last_used: Instant::now() - Duration::from_secs(age),
            dead: false,
            ready: false,
            retryable: false,
        };
        let mut pool = Pool {
            sessions: vec![
                make("A", &root, 4),
                make("B", &root, 3),
                make("C", &other, 2),
                make("D", &other, 1),
            ],
        };
        pool.make_room("E", &root);
        assert_eq!(pool.sessions.len(), 3);
        assert!(pool
            .sessions
            .iter()
            .all(|session| session.server.name != "A"));
        pool.sessions.push(make("E", &root, 0));
        pool.make_room("F", &root);
        assert_eq!(pool.sessions.len(), 3);
        assert!(pool
            .sessions
            .iter()
            .all(|session| session.server.name != "B"));
    }
}
