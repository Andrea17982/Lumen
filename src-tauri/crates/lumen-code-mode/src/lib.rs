//! Isolated QuickJS worker. Tool access remains with the host.
use rquickjs::{CatchResultExt, Context, Ctx, Function, Runtime, Value as JsValue};
use serde_json::Value;
use std::{
    cell::Cell,
    rc::Rc,
    sync::mpsc as blocking,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
pub const TIMEOUT: Duration = Duration::from_secs(120);
pub const CALL_LIMIT: usize = 200;
pub const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
pub const CONTEXT: &str = "\0context";
pub const LLM: &str = "\0llm";
const BINDINGS: &str = r#"
(() => {
    const parse = JSON.parse, stringify = JSON.stringify, create = Object.create;
    const freeze = Object.freeze, define = Object.defineProperties;
    const slice = Function.call.bind(String.prototype.slice);
    const NativePromise = Promise, NativeError = Error, root = globalThis;
    const isArray = Array.isArray, Handler = Proxy;
    let tools, log, preview, sleep, context, llm, console, searchTools, describeTool;
    define(root, {
        tools: {get: () => tools}, log: {get: () => log}, console: {get: () => console},
        searchTools: {get: () => searchTools}, describeTool: {get: () => describeTool},
        preview: {get: () => preview}, sleep: {get: () => sleep},
        context: {get: () => context}, llm: {get: () => llm}
    });
    const string = value => typeof value === 'string' ? value : (stringify(value) ?? 'undefined');
    return (send, append, catalog, rlm, inference) => {
        const pending = create(null);
        const call = (name, args) => new NativePromise(resolve => {
            const id = send(name, stringify(args) ?? 'null');
            if (id < 0) throw new NativeError(
                id === -1 ? 'Code Mode call limit reached' : 'Invalid or expired Code Mode call'
            );
            pending[id] = resolve;
        });
        // Expose the joined text blocks without adding bytes to a returned result.
        const withText = result => {
            if (result && typeof result === 'object' && isArray(result.content) && !('text' in result)) {
                let text = '';
                for (let i = 0; i < result.content.length; i++) {
                    const block = result.content[i];
                    if (block && block.type === 'text') text += (text ? '\n' : '') + string(block.text);
                }
                define(result, {text: {value: text}});
            }
            return result;
        };
        const entries = parse(catalog), names = [], known = create(null), about = create(null);
        for (let i = 0; i < entries.length; i++) {
            const name = entries[i].name;
            names[i] = name;
            about[name] = entries[i];
            known[name] = async (args = {}) => {
                if (args === null || typeof args !== 'object' || isArray(args))
                    throw new NativeError('tools.' + name + ' takes one object argument, for example tools.' + name + '({...}). Use describeTool(' + stringify(name) + ') for its parameters.');
                return withText(await call(name, args));
            };
        }
        const copy = value => parse(stringify(value));
        describeTool = name => {
            if (!about[name]) throw new NativeError('Unknown tool ' + string(name) + '. Use searchTools(query).');
            return copy(about[name]);
        };
        searchTools = (query, limit = 10) => {
            const words = string(query).toLowerCase().split(/[^a-z0-9]+/);
            const found = [];
            for (let i = 0; i < entries.length; i++) {
                const text = (entries[i].name + ' ' + string(entries[i].description ?? '')).toLowerCase();
                let score = 0;
                for (let w = 0; w < words.length; w++) if (words[w] && text.includes(words[w])) score++;
                if (score) found[found.length] = [score, i];
            }
            found.sort((a, b) => b[0] - a[0] || a[1] - b[1]);
            const out = [];
            for (let i = 0; i < found.length && i < limit; i++) {
                const entry = entries[found[i][1]];
                out[i] = {name: entry.name, description: entry.description ?? ''};
            }
            return out;
        };
        const common = (a, b, back) => {
            let n = 0;
            while (n < a.length && n < b.length &&
                (back ? a[a.length - 1 - n] === b[b.length - 1 - n] : a[n] === b[n])) n++;
            return n;
        };
        const quiet = create(null);
        quiet.then = quiet.constructor = quiet.toJSON = quiet.toString = quiet.valueOf = quiet.length = quiet.prototype = true;
        tools = new Handler(freeze(known), {get: (target, key) => {
            if (typeof key !== 'string' || key in target || quiet[key]) return target[key];
            let best = '', score = 0;
            for (let i = 0; i < names.length; i++) {
                const s = 2 * common(key, names[i], true) + common(key, names[i], false);
                if (s > score) { best = names[i]; score = s; }
            }
            throw new NativeError('Unknown tool ' + key + (score >= 6 ? '; did you mean ' + best + '?' : '.') +
                ' Available: ' + names.slice(0, 24).join(', '));
        }});
        log = value => append(string(value));
        const line = (...values) => { let text = ''; for (let i = 0; i < values.length; i++) text += (i ? ' ' : '') + string(values[i]); append(text); };
        console = freeze({log: line, info: line, warn: line, error: line, debug: line});
        preview = value => slice(string(value), 0, 1024);
        sleep = ms => call('', ms);
        const unpack = async promise => {
            const result = await promise;
            if (result.error) throw new NativeError(result.error);
            return result.value;
        };
        if (rlm) {
            const read = args => unpack(call('\0context', args));
            context = freeze({
                list: () => read({method:'list'}),
                get: id => read({method:'get', id}),
                slice: (id, start, end) => read({method:'slice', id, start, end}),
                // Accept a RegExp literal too: models write /EVENT/ as often as 'EVENT'.
                grep: (id, pattern, limit) => read({method:'grep', id, limit, pattern:
                    pattern instanceof RegExp ? (pattern.flags.includes('i') ? '(?i)' : '') + pattern.source : pattern}),
                chunks: (id, size) => read({method:'chunks', id, size})
            });
        }
        if (inference) {
            llm = (prompt, {effort, maxTokens} = {}) => unpack(call('\0llm', {prompt, effort, maxTokens}));
        }
        return (id, value) => {
            const resolve = pending[id];
            delete pending[id];
            resolve(parse(value));
        };
    };
})()
"#;

pub struct Request {
    pub id: usize,
    pub name: String,
    pub args: Value,
}

pub struct Script {
    pub code: String,
    pub names: String,
    pub rlm: bool,
    pub inference: bool,
    pub deadline: Instant,
    pub requests: mpsc::UnboundedSender<Request>,
    pub replies: blocking::Receiver<(usize, Value)>,
    pub done: oneshot::Sender<Result<String, ScriptError>>,
}

#[derive(Debug)]
pub enum ScriptError {
    Syntax(String),
    Other(String),
}

impl From<String> for ScriptError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<&str> for ScriptError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax(message) | Self::Other(message) => f.write_str(message),
        }
    }
}

pub fn start(cancel: watch::Receiver<bool>) -> Result<blocking::Sender<Script>, String> {
    let (send, scripts) = blocking::channel::<Script>();
    std::thread::Builder::new()
        .name("lumen-code".into())
        .spawn(move || {
            let Ok(runtime) = Runtime::new() else { return };
            runtime.set_memory_limit(256 * 1024 * 1024);
            let deadline = Rc::new(Cell::new(Instant::now() + TIMEOUT));
            let until = deadline.clone();
            let cancelled = cancel.clone();
            runtime.set_interrupt_handler(Some(Box::new(move || {
                *cancelled.borrow() || Instant::now() >= until.get()
            })));
            let Ok(context) = Context::full(&runtime) else {
                return;
            };
            context.with(|ctx| {
                let Ok(syntax_error) = ctx.globals().get::<_, Function>("SyntaxError") else {
                    return;
                };
                let Ok(bindings) = ctx.eval::<Function, _>(BINDINGS) else {
                    return;
                };
                while let Ok(script) = scripts.recv() {
                    deadline.set(script.deadline);
                    let (output, reusable) =
                        evaluate(&ctx, &bindings, &syntax_error, &script, &cancel);
                    let _ = script.done.send(output);
                    if !reusable {
                        break;
                    }
                }
            });
        })
        .map_err(|_| "Cannot start Code Mode thread")?;
    Ok(send)
}
// Point the model at the failing script line and the usual cause.
fn annotate(error: ScriptError, code: &str) -> ScriptError {
    let explain = |mut message: String| {
        let position = message.split("eval_script:").nth(1).and_then(|rest| {
            let mut parts = rest.split(|c: char| !c.is_ascii_digit());
            Some((
                parts.next()?.parse::<usize>().ok()?,
                parts.next()?.parse::<usize>().ok()?,
            ))
        });
        if let Some(line) = position.and_then(|(line, column)| {
            let text = code.lines().nth(line.checked_sub(1)?)?.trim_end();
            let start = column.saturating_sub(80);
            let shown: String = text.chars().skip(start).take(160).collect();
            Some(format!(
                "{line}: {}{shown}",
                if start > 0 { "…" } else { "" }
            ))
        }) {
            message = format!("{}\nScript line {line}", message.trim_end());
        }
        let hint = if message.contains("not a function") {
            "Tool calls resolve to {content, isError, text}, not arrays: parse r.text (for example r.text.split('\\n')). Only listed tool names exist."
        } else if message.contains("is not defined") {
            "Available globals: tools, log, console.log, preview, sleep, plus context and llm when listed. There is no fs, fetch, require or process."
        } else if message.contains("cannot read property") {
            "A value is undefined or null: await every tool call and check its shape with preview(r) before reading fields."
        } else {
            return message;
        };
        format!("{}\nHint: {hint}", message.trim_end())
    };
    match error {
        ScriptError::Syntax(message) => ScriptError::Syntax(explain(message)),
        ScriptError::Other(message) => ScriptError::Other(explain(message)),
    }
}

fn js_error(error: rquickjs::CaughtError<'_>) -> String {
    if let rquickjs::CaughtError::Exception(exception) = &error {
        if let Ok(name) = exception.as_object().get::<_, String>("name") {
            let text = exception.to_string();
            return format!("{name}{}", text.strip_prefix("Error").unwrap_or(&text));
        }
    }
    error.to_string()
}

fn fails_to_compile(ctx: &Ctx<'_>, code: &str) -> bool {
    use rquickjs::qjs;
    let Ok(source) = std::ffi::CString::new(code) else {
        return false;
    };
    let raw = ctx.as_raw().as_ptr();
    // This thread owns the live context. COMPILE_ONLY never runs the script.
    // Release either the owned compiled value or the pending exception here.
    unsafe {
        let compiled = qjs::JS_Eval(
            raw,
            source.as_ptr(),
            code.len() as _,
            c"eval_script".as_ptr(),
            (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32,
        );
        if qjs::JS_IsException(compiled) {
            qjs::JS_FreeValue(raw, qjs::JS_GetException(raw));
            true
        } else {
            qjs::JS_FreeValue(raw, compiled);
            false
        }
    }
}

fn evaluate<'js>(
    ctx: &Ctx<'js>,
    bindings: &Function<'js>,
    syntax_error: &Function<'js>,
    script: &Script,
    cancel: &watch::Receiver<bool>,
) -> (Result<String, ScriptError>, bool) {
    let issued = Rc::new(Cell::new(0));
    let count = issued.clone();
    let active = Rc::new(Cell::new(true));
    let submitting = active.clone();
    let mut bytes = 0;
    let requests = script.requests.clone();
    let submit = move |name: String, raw: String| -> i32 {
        let id = count.get();
        if id >= CALL_LIMIT {
            return -1;
        }
        if !submitting.get()
            || raw.len() > OUTPUT_LIMIT + 64 * 1024
            || bytes + raw.len() > 8 * 1024 * 1024
            || requests.is_closed()
        {
            return -2;
        }
        let Ok(args) = serde_json::from_str::<Value>(&raw) else {
            return -2;
        };
        if if name.is_empty() {
            !args
                .as_u64()
                .is_some_and(|ms| ms <= TIMEOUT.as_millis() as u64)
        } else {
            !args.is_object()
        } {
            return -2;
        }
        count.set(id + 1);
        bytes += raw.len();
        if requests.send(Request { id, name, args }).is_err() {
            return -2;
        }
        id as i32
    };
    let logs = Rc::new(std::cell::RefCell::new(String::new()));
    let output = logs.clone();
    let logging = active.clone();
    let append = move |line: String| {
        if !logging.get() {
            return;
        }
        let mut output = output.borrow_mut();
        if output.len() + line.len() < OUTPUT_LIMIT {
            output.push_str(&line);
            output.push('\n');
        } else if !output.ends_with("[log limit reached]\n") {
            output.push_str("[log limit reached]\n");
        }
    };
    let stopped =
        || *cancel.borrow() || Instant::now() >= script.deadline || script.done.is_closed();
    let mut settled = false;
    let run = || -> Result<String, ScriptError> {
        let send = Function::new(ctx.clone(), rquickjs::function::MutFn::from(submit))
            .catch(ctx)
            .map_err(|e| e.to_string())?;
        let log = Function::new(ctx.clone(), append)
            .catch(ctx)
            .map_err(|e| e.to_string())?;
        let resolve: Function = bindings
            .call((
                send,
                log,
                script.names.as_str(),
                script.rlm,
                script.inference,
            ))
            .catch(ctx)
            .map_err(|e| e.to_string())?;
        let value = match ctx.eval::<JsValue, _>(script.code.as_str()).catch(ctx) {
            Ok(value) => value,
            Err(error) => {
                active.set(false);
                settled = issued.get() == 0;
                let syntax = matches!(&error, rquickjs::CaughtError::Exception(e)
                    if e.as_object().is_instance_of(syntax_error))
                    && !stopped()
                    && fails_to_compile(ctx, &script.code);
                let message = js_error(error);
                return Err(if syntax {
                    ScriptError::Syntax(message)
                } else {
                    message.into()
                });
            }
        };
        let mut received = 0;
        loop {
            if stopped() {
                return Err("Code Mode script cancelled or timed out".into());
            }
            if ctx.execute_pending_job() {
                continue;
            }
            if received == issued.get() {
                active.set(false);
                settled = true;
                let result = if let Some(promise) = value.as_promise() {
                    promise
                        .result::<JsValue>()
                        .ok_or("Code Mode returned a pending Promise with no remaining work")?
                        .catch(ctx)
                        .map_err(js_error)?
                } else {
                    value
                };
                let text = if let Some(text) = result.as_string() {
                    text.to_string().catch(ctx).map_err(|e| e.to_string())?
                } else {
                    ctx.json_stringify(result)
                        .catch(ctx)
                        .map_err(js_error)?
                        .map(|text| text.to_string())
                        .transpose()
                        .catch(ctx)
                        .map_err(|e| e.to_string())?
                        .unwrap_or_default()
                };
                if text.len() > OUTPUT_LIMIT {
                    return Err("Code Mode result exceeds 2 MiB; select fewer fields".into());
                }
                let mut out = std::mem::take(&mut *logs.borrow_mut());
                out.push_str(&text);
                return Ok(out);
            }
            match script.replies.recv_timeout(Duration::from_millis(10)) {
                Ok((id, value)) => {
                    resolve
                        .call::<_, ()>((id, value.to_string()))
                        .catch(ctx)
                        .map_err(|e| e.to_string())?;
                    received += 1;
                }
                Err(blocking::RecvTimeoutError::Timeout) => {}
                Err(blocking::RecvTimeoutError::Disconnected) => {
                    return Err("Code Mode bridge closed".into())
                }
            }
        }
    };
    let output = run().map_err(|error| annotate(error, &script.code));
    active.set(false);
    *logs.borrow_mut() = String::new();
    (output, settled && !stopped() && !ctx.execute_pending_job())
}
