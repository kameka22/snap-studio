//! Create's conversations with OpenCode, over its Agent Client Protocol
//! (`opencode acp`: JSON-RPC 2.0, one message per line on stdin/stdout).
//!
//! The counterpart of `claude_pty.rs` for every provider but Anthropic. One
//! OpenCode process per open conversation: it is initialized, then its ACP
//! session is created or — after a restart of the app — loaded again from
//! the id kept in the conversation (`ia::ConversationAgent`). Prompts are
//! sent one at a time; what OpenCode streams back (`session/update`) is
//! turned into the events the chat view already knows (`Translator`), and
//! its permission requests become the view's permission cards.
//!
//! Our own log (`chat.jsonl`) stays the conversation's history: the
//! updates OpenCode replays when a session is loaded are not shown again.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use crate::claude_pty::Listener;

/// The ACP version we speak.
const PROTOCOL_VERSION: u64 = 1;
/// How long OpenCode may take to answer a setup request (initialize,
/// session/new or session/load: the first run downloads its models list).
const SETUP_TIMEOUT: Duration = Duration::from_secs(120);
/// What is kept of OpenCode's stderr, for the message when it stops.
const STDERR_CAP: usize = 4_000;
/// How long a closed OpenCode may take to end by itself before it is killed.
const CLOSE_GRACE: Duration = Duration::from_secs(3);
/// How long a stopped turn may take to end before OpenCode is closed: a
/// provider retrying, or an OpenCode that no longer answers, would keep the
/// turn forever.
const CANCEL_GRACE: Duration = Duration::from_secs(10);

// ------------------------------------------------------------ launch

/// The `opencode` executable: the one the app installed (the tested
/// version), else the user's own — on the PATH, or where its installer puts
/// it (`~/.opencode/bin`).
pub fn program() -> Option<PathBuf> {
    crate::opencode_install::installed().or_else(|| crate::util::which("opencode")).or_else(|| {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        let name = if cfg!(windows) { "opencode.exe" } else { "opencode" };
        Some(PathBuf::from(home).join(".opencode").join("bin").join(name)).filter(|p| p.is_file())
    })
}

/// `provider/model`, split; none for a Claude model.
pub fn split_model(m: &str) -> Option<(&str, &str)> {
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c));
    m.split_once('/').filter(|(p, rest)| ok(p) && !rest.is_empty() && rest.split('/').all(ok))
}

/// One OpenCode to start.
pub struct Spec {
    /// Registry key: the conversation id.
    pub key: String,
    /// The `opencode` executable.
    pub program: PathBuf,
    pub cwd: PathBuf,
    /// The ACP session to load; none: a new one.
    pub session_id: Option<String>,
    /// `provider/model`, as OpenCode names it.
    pub model: String,
    /// OpenCode's configuration (`OPENCODE_CONFIG_CONTENT`): `config` for
    /// Create, `snappy_config` for Snappy.
    pub config: Value,
    /// MCP servers given to the ACP session (`session/new`, `session/load`),
    /// as ACP describes them: over stdin, never on the command line.
    pub mcp_servers: Vec<Value>,
    /// More environment for OpenCode.
    pub envs: Vec<(String, String)>,
}

/// OpenCode's configuration for a conversation, passed inline
/// (`OPENCODE_CONFIG_CONTENT`, above the user's own files): files of the
/// workspace are written without asking, commands and the web ask in the
/// chat, and OpenCode's file tools are refused anything outside the
/// workspace, without a card. Not a sandbox: a command, once allowed, runs
/// with the user's rights. The model is chosen over ACP once the session is
/// there (`session/set_config_option`).
pub fn config() -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "autoupdate": false,
        "share": "disabled",
        "permission": {
            "edit": "allow",
            "bash": "ask",
            "webfetch": "ask",
            "external_directory": "deny",
        },
    })
}

/// Snappy's configuration: none of OpenCode's own tools, only the app's MCP
/// server (`snappy_mcp.rs`), whose tools ask nothing — the approvals are
/// the server's, as with Claude. OpenCode 2 names an MCP tool
/// `<server>_<tool>` and checks it under that name; the last matching rule
/// wins. `execute` is Code Mode, which may carry the MCP tools: each tool a
/// program calls is checked again under its own name, so OpenCode's own
/// stay refused.
pub fn snappy_config() -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "autoupdate": false,
        "share": "disabled",
        "permissions": [
            { "action": "*", "resource": "*", "effect": "deny" },
            { "action": format!("{}_*", crate::snappy_mcp::SERVER), "resource": "*", "effect": "allow" },
            { "action": "execute", "resource": "*", "effect": "allow" },
        ],
    })
}

/// The models OpenCode can use (`provider/model`): its free ones and those
/// of the providers signed in.
pub fn models() -> Result<Vec<String>> {
    Ok(parse_models(&run(&["models"], None)?))
}

/// Ollama on this computer, where OpenCode looks for it (its built-in
/// `ollama` provider, no configuration needed).
const OLLAMA: &str = "http://127.0.0.1:11434";
/// A model of Ollama OpenCode does not know yet: asked again this many
/// times, this long apart, while OpenCode discovers it.
const OLLAMA_SELECT_TRIES: u32 = 3;
const OLLAMA_SELECT_WAIT: Duration = Duration::from_secs(1);

/// Ollama's models, as OpenCode names them (`ollama/<model>`): those that
/// chat and call tools, without which a conversation can neither write nor
/// export (OpenCode itself also lists those without tools). Asked here
/// because OpenCode discovers them in the background: a one-shot `opencode
/// models` may exit before. None when Ollama is not running.
pub async fn ollama_models() -> Vec<String> {
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(3)).build() else {
        return vec![];
    };
    let tags = match client.get(format!("{OLLAMA}/api/tags")).send().await.and_then(|r| r.error_for_status()) {
        Ok(r) => r.json::<Value>().await.unwrap_or_default(),
        Err(_) => return vec![],
    };
    // Each model's capabilities, asked all at once.
    let mut shows = tokio::task::JoinSet::new();
    for name in ollama_tag_names(&tags) {
        let client = client.clone();
        shows.spawn(async move {
            let show = client
                .post(format!("{OLLAMA}/api/show"))
                .json(&json!({ "model": name }))
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .ok()?;
            ollama_usable(&show.json::<Value>().await.ok()?).then(|| format!("ollama/{name}"))
        });
    }
    let mut out: Vec<String> = shows.join_all().await.into_iter().flatten().collect();
    out.sort();
    out
}

/// The model names of Ollama's `/api/tags`, sorted.
fn ollama_tag_names(tags: &Value) -> Vec<String> {
    let mut names: Vec<String> = tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["model"].as_str().filter(|n| !n.is_empty() && split_model(&format!("ollama/{n}")).is_some()))
        .map(String::from)
        .collect();
    names.sort();
    names
}

/// Whether a model of Ollama's `/api/show` chats and calls tools.
fn ollama_usable(show: &Value) -> bool {
    let has = |cap: &str| show["capabilities"].as_array().is_some_and(|c| c.iter().any(|x| x == cap));
    has("completion") && has("tools")
}

/// Ollama's models seen by `ollama_models`, from an Ollama model id.
pub fn is_ollama(model: &str) -> bool {
    model.starts_with("ollama/")
}

/// OpenCode's models, Ollama's replaced by those asked of it, sorted.
pub fn merge_models(mut models: Vec<String>, ollama: Vec<String>) -> Vec<String> {
    models.retain(|m| !is_ollama(m));
    models.extend(ollama);
    models.sort();
    models.dedup();
    models
}

/// Runs an `opencode` command to its end, `input` on its stdin: its output,
/// or its error output as the error.
fn run(args: &[&str], input: Option<&str>) -> Result<String> {
    let program = program().ok_or_else(|| anyhow!(crate::t!("err.no_opencode")))?;
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(path) = crate::pty::child_path() {
        cmd.env("PATH", path);
    }
    crate::util::no_window(&mut cmd);
    let mut child = cmd.spawn()?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(anyhow!(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `opencode models`' lines: one `provider/model` each.
pub fn parse_models(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.split_once('/').is_some_and(|(p, m)| !p.is_empty() && !m.is_empty() && !l.contains(' ')))
        .map(String::from)
        .collect()
}

/// A provider's API key, given to OpenCode: the last resort when the
/// provider has no sign-in page. OpenCode 2 keeps its credentials in its own
/// database (`auth.json` is read once, when it upgrades), and its `auth
/// login` asks for a key only in a terminal: the key goes in through `auth
/// import` (on stdin, never on the command line), then becomes the
/// provider's active one (`auth switch`).
pub fn set_key(provider: &str, key: &str) -> Result<()> {
    let key = key.trim();
    if provider.is_empty() || !provider.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(anyhow!("unknown provider: {provider}"));
    }
    if key.is_empty() || key.chars().any(char::is_whitespace) {
        return Err(anyhow!("empty or malformed API key"));
    }
    let id = format!("cred_snapstudio_{}", uuid::Uuid::new_v4().simple());
    run(&["auth", "import"], Some(&key_import(&id, provider, key).to_string()))?;
    run(&["auth", "switch", provider, &id], None)?;
    Ok(())
}

/// One key credential in `opencode auth export`'s format, which `auth
/// import` reads.
fn key_import(id: &str, provider: &str, key: &str) -> Value {
    json!([{
        "id": id,
        "integrationID": provider,
        "label": "Snap Studio",
        "active": true,
        "value": { "type": "key", "key": key },
    }])
}

// ------------------------------------------------------------ translation

/// The view's name for an OpenCode tool, as Claude's tools are named.
pub fn tool_name(title: &str, kind: &str) -> String {
    match title.to_ascii_lowercase().as_str() {
        "bash" | "shell" => "Bash".into(),
        "write" => "Write".into(),
        "edit" | "patch" | "apply_patch" | "multiedit" => "Edit".into(),
        "read" => "Read".into(),
        "grep" => "Grep".into(),
        "glob" => "Glob".into(),
        "list" | "ls" => "LS".into(),
        "webfetch" => "WebFetch".into(),
        "websearch" => "WebSearch".into(),
        "todowrite" | "todoread" => "TodoWrite".into(),
        "task" | "subagent" => "Task".into(),
        // The app's MCP tools, as Claude names them (`mcp__server__tool`).
        t if t.starts_with(&format!("{}_", crate::snappy_mcp::SERVER)) => {
            format!("mcp__{}__{}", crate::snappy_mcp::SERVER, &title[crate::snappy_mcp::SERVER.len() + 1..])
        }
        _ => match kind {
            "execute" => "Bash".into(),
            "edit" => "Edit".into(),
            "read" => "Read".into(),
            "search" => "Grep".into(),
            "fetch" => "WebFetch".into(),
            _ if !title.is_empty() => title.to_string(),
            _ => "Tool".into(),
        },
    }
}

/// A tool's input with the keys the view summarizes (`file_path`). The
/// view's `name` (`tool_name`) says whether a `path` is a file's: OpenCode 2
/// names it `path`, OpenCode 1 `filePath`.
pub fn tool_input(raw: &Value, name: &str) -> Value {
    let mut input = match raw {
        Value::Object(o) => o.clone(),
        _ => return json!({}),
    };
    if let Some(p) = input.remove("filePath") {
        input.insert("file_path".into(), p);
    }
    if matches!(name, "Read" | "Write" | "Edit") && !input.contains_key("file_path") {
        if let Some(p) = input.remove("path") {
            input.insert("file_path".into(), p);
        }
    }
    input.remove("cwd");
    Value::Object(input)
}

/// The text of a finished tool call: its content blocks, or its raw output.
fn tool_output(update: &Value) -> String {
    let from_content: Vec<String> = update["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["type"].as_str() {
            Some("content") => c["content"]["text"].as_str().map(String::from),
            Some("diff") => c["path"].as_str().map(String::from),
            _ => None,
        })
        .collect();
    if !from_content.is_empty() {
        return from_content.join("\n");
    }
    match &update["rawOutput"] {
        Value::String(s) => s.clone(),
        v => v["output"].as_str().or_else(|| v["error"].as_str()).unwrap_or_default().to_string(),
    }
}

/// OpenCode's session updates, as the chat view's events.
///
/// Text streams as `stream_event` deltas (shown, never logged) and is
/// delivered whole as an `assistant` message when the next message, a tool
/// or the end of the turn comes. A tool shows once its input is known, and
/// its result when it ends.
#[derive(Default)]
pub struct Translator {
    message: Option<String>,
    text: String,
    calls: HashMap<String, (String, String, Value)>,
    shown: HashSet<String>,
    pub usage: Value,
}

impl Translator {
    /// The text received since the last delivery, as an `assistant` event.
    pub fn flush(&mut self) -> Vec<Value> {
        let id = self.message.take();
        let text = std::mem::take(&mut self.text);
        if text.trim().is_empty() {
            return Vec::new();
        }
        vec![json!({ "type": "assistant", "message": { "id": id, "content": [{ "type": "text", "text": text }] } })]
    }

    fn tool_use(&mut self, id: &str) -> Vec<Value> {
        if self.shown.contains(id) {
            return Vec::new();
        }
        let Some((title, kind, raw)) = self.calls.get(id).cloned() else { return Vec::new() };
        self.shown.insert(id.to_string());
        let mut out = self.flush();
        let name = tool_name(&title, &kind);
        let input = tool_input(&raw, &name);
        out.push(json!({
            "type": "assistant",
            "message": { "id": format!("tool-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] },
        }));
        out
    }

    /// The view events of one `session/update`'s `update`.
    pub fn update(&mut self, u: &Value) -> Vec<Value> {
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                let Some(text) = u["content"]["text"].as_str() else { return Vec::new() };
                let mut out = Vec::new();
                let id = u["messageId"].as_str().map(String::from);
                if id.is_some() && self.message.is_some() && id != self.message {
                    out.extend(self.flush());
                }
                if self.text.is_empty() {
                    out.push(json!({ "type": "stream_event", "event": { "type": "message_start" } }));
                }
                if id.is_some() {
                    self.message = id;
                }
                self.text.push_str(text);
                out.push(json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } } }));
                out
            }
            Some("tool_call") | Some("tool_call_update") => {
                let Some(id) = u["toolCallId"].as_str() else { return Vec::new() };
                let entry = self.calls.entry(id.to_string()).or_insert_with(|| (String::new(), String::new(), json!({})));
                // OpenCode 2 names the tool (`name`, "shell") and titles the
                // call ("ls"). OpenCode 1 had no name: its first title was
                // the tool's, later ones described the call.
                if let Some(n) = u["name"].as_str().filter(|n| !n.is_empty()) {
                    entry.0 = n.to_string();
                } else if entry.0.is_empty() {
                    if let Some(t) = u["title"].as_str() {
                        entry.0 = t.to_string();
                    }
                }
                if let Some(k) = u["kind"].as_str() {
                    entry.1 = k.to_string();
                }
                if u["rawInput"].as_object().is_some_and(|o| o.keys().any(|k| k != "cwd")) {
                    entry.2 = u["rawInput"].clone();
                }
                let status = u["status"].as_str().unwrap_or_default();
                let mut out = Vec::new();
                if matches!(status, "in_progress" | "completed" | "failed") {
                    out.extend(self.tool_use(id));
                }
                if matches!(status, "completed" | "failed") {
                    let text = tool_output(u);
                    let content = crate::chat::slim_content(&json!([{ "type": "tool_result", "content": text }]));
                    let mut result = content[0].clone();
                    result["tool_use_id"] = json!(id);
                    result["is_error"] = json!(status == "failed");
                    out.push(json!({ "type": "user", "message": { "content": [result] } }));
                }
                out
            }
            Some("usage_update") => {
                // OpenCode 2's cost is `{ amount, currency }`.
                let cost = if u["cost"].is_object() { u["cost"]["amount"].clone() } else { u["cost"].clone() };
                self.usage = json!({ "used": u["used"], "size": u["size"], "cost": cost });
                Vec::new()
            }
            // The provider failed and OpenCode tries again by itself, until
            // it gives up or the turn is stopped: said in the chat, else the
            // turn would seem to wait for nothing.
            Some("session_info_update") => match u["_meta"]["opencode/retry"].as_object() {
                Some(retry) => vec![json!({
                    "type": "system",
                    "subtype": "opencode_retry",
                    "attempt": retry.get("attempt").cloned().unwrap_or(Value::Null),
                    "next_retry_at": retry.get("nextRetryAt").cloned().unwrap_or(Value::Null),
                    "error": retry_message(retry.get("error").unwrap_or(&Value::Null)),
                })],
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}

/// The tool a permission request is for, as the view names it.
fn request_tool(params: &Value) -> String {
    let call = &params["toolCall"];
    let kind = call["kind"].as_str().unwrap_or_default();
    // OpenCode 2 names the tool (`name`); its title describes the call.
    let named = call["name"].as_str().filter(|n| !n.is_empty());
    let title = named.or_else(|| call["title"].as_str()).unwrap_or_default();
    tool_name(if named.is_none() && kind == "execute" { "bash" } else { title }, kind)
}

/// A command is allowed once at a time, never "always": nothing confines
/// it, so each one is seen before it runs.
fn may_always(params: &Value) -> bool {
    request_tool(params) != "Bash" && params["options"].as_array().into_iter().flatten().any(|o| o["kind"] == "allow_always")
}

/// An OpenCode permission request as the view's permission card.
pub fn request_event(request_id: &str, params: &Value) -> Value {
    let call = &params["toolCall"];
    let name = request_tool(params);
    let can_always = may_always(params);
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": {
            "subtype": "can_use_tool",
            "input": tool_input(&call["rawInput"], &name),
            "tool_name": name,
            "interactive": false,
            "can_always": can_always,
        },
    })
}

/// The option answering a permission request: the first of the wanted kind
/// that OpenCode offers.
pub fn chosen_option(params: &Value, allow: bool, always: bool) -> Option<String> {
    let wanted: &[&str] = match (allow, always && may_always(params)) {
        (true, true) => &["allow_always", "allow_once"],
        (true, false) => &["allow_once"],
        (false, _) => &["reject_once", "reject_always"],
    };
    let options = params["options"].as_array()?;
    wanted.iter().find_map(|k| options.iter().find(|o| o["kind"] == *k).and_then(|o| o["optionId"].as_str()).map(String::from))
}

/// What a retried error says (`{ type, message, … }`), in a line.
fn retry_message(error: &Value) -> String {
    let text = error["message"].as_str().or_else(|| error.as_str()).or_else(|| error["type"].as_str()).unwrap_or_default();
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// Whether an error from OpenCode is about signing in to its provider.
pub fn is_auth_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    ["unauthorized", "status 401", " 401 ", "api key", "apikey", "authentication", "not authenticated", "auth required"]
        .iter()
        .any(|k| m.contains(k))
}

// ------------------------------------------------------------ sessions

#[derive(Default)]
struct Turns {
    active: Option<String>,
    queued: usize,
    cancelled: usize,
}

impl Turns {
    fn is_busy(&self) -> bool {
        self.active.is_some() || self.queued > 0
    }
}

struct Session {
    /// None once closed: OpenCode reads the end of its input and stops.
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, Sender<Value>>>,
    /// Permission requests waiting for the user: view id → (JSON-RPC id,
    /// params).
    requests: Mutex<HashMap<String, (Value, Value)>>,
    translator: Mutex<Translator>,
    turns: Mutex<Turns>,
    /// Updates are a loaded session's history, not new.
    replaying: AtomicBool,
    /// Closing: a message sent now starts a new OpenCode.
    retired: AtomicBool,
    /// The number of the turn in progress (0: none yet), and whether Stop
    /// was asked for it.
    turn_no: AtomicU64,
    cancelling: AtomicBool,
    /// OpenCode's process id, which is also its process group's.
    pid: u32,
    prompts: Mutex<Option<Sender<String>>>,
    stderr: Mutex<String>,
}

impl Session {
    fn write(&self, msg: &Value) -> Result<()> {
        let mut guard = self.stdin.lock().unwrap();
        let s = guard.as_mut().ok_or_else(|| anyhow!(crate::t!("err.terminal_closed")))?;
        let mut line = msg.to_string();
        line.push('\n');
        s.write_all(line.as_bytes())?;
        s.flush()?;
        Ok(())
    }

    /// Sends a request; its answer comes back on the receiver.
    fn request(&self, method: &str, params: Value) -> Result<Receiver<Value>> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        Ok(rx)
    }

    /// A request answered within `timeout`: its result, or its error.
    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let rx = self.request(method, params)?;
        let answer = rx.recv_timeout(timeout).map_err(|_| anyhow!("OpenCode did not answer {method}"))?;
        rpc_result(answer)
    }
}

/// A JSON-RPC answer: its result, or its error as one.
fn rpc_result(answer: Value) -> Result<Value> {
    if let Some(e) = answer.get("error") {
        let msg = e["message"].as_str().unwrap_or("error");
        let detail = e["data"].as_str().or_else(|| e["data"]["message"].as_str()).unwrap_or_default();
        return Err(anyhow!(if detail.is_empty() { msg.to_string() } else { format!("{msg}: {detail}") }));
    }
    Ok(answer["result"].clone())
}

fn sessions() -> &'static Mutex<HashMap<String, Arc<Session>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<Session>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn session(key: &str) -> Option<Arc<Session>> {
    sessions().lock().unwrap().get(key).filter(|s| !s.retired.load(Ordering::SeqCst)).cloned()
}

pub fn is_open(key: &str) -> bool {
    session(key).is_some()
}

pub fn is_busy(key: &str) -> bool {
    session(key).is_some_and(|s| s.turns.lock().unwrap().is_busy())
}

/// Starts OpenCode with `prompt` as its first message. `on_session` gets the
/// ACP session id once it is known (new, or a fresh one when the stored
/// one could not be loaded), for the conversation to keep.
pub fn start(spec: Spec, prompt: String, listener: Listener, on_session: Box<dyn Fn(&str) + Send>) -> Result<()> {
    if is_open(&spec.key) {
        return Err(anyhow!("OpenCode is already running for this conversation"));
    }
    let mut cmd = Command::new(&spec.program);
    cmd.arg("acp")
        .current_dir(&spec.cwd)
        .env("OPENCODE_CONFIG_CONTENT", spec.config.to_string())
        .envs(spec.envs.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = crate::pty::child_path() {
        cmd.env("PATH", path);
    }
    // A group of its own: the commands its shell tool starts end with it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    crate::util::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| anyhow!(crate::t!("err.no_opencode") + &format!(" ({e})")))?;
    let pid = child.id();
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let stderr = child.stderr.take();
    let (ptx, prx) = channel::<String>();
    let sess = Arc::new(Session {
        stdin: Mutex::new(Some(stdin)),
        child: Mutex::new(child),
        next_id: AtomicU64::new(1),
        pending: Mutex::new(HashMap::new()),
        requests: Mutex::new(HashMap::new()),
        translator: Mutex::new(Translator::default()),
        turns: Mutex::new(Turns { queued: 1, ..Turns::default() }),
        replaying: AtomicBool::new(false),
        retired: AtomicBool::new(false),
        turn_no: AtomicU64::new(0),
        cancelling: AtomicBool::new(false),
        pid,
        prompts: Mutex::new(Some(ptx.clone())),
        stderr: Mutex::new(String::new()),
    });
    sessions().lock().unwrap().insert(spec.key.clone(), sess.clone());

    if let Some(mut err) = stderr {
        let s = sess.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut kept = s.stderr.lock().unwrap();
                kept.push_str(&String::from_utf8_lossy(&buf[..n]));
                if kept.len() > STDERR_CAP {
                    let cut = kept.len() - STDERR_CAP;
                    let cut = (cut..kept.len()).find(|i| kept.is_char_boundary(*i)).unwrap_or(0);
                    kept.drain(..cut);
                }
            }
        });
    }

    {
        let s = sess.clone();
        let l = listener.clone();
        let key = spec.key.clone();
        std::thread::spawn(move || read_loop(&key, s, BufReader::new(stdout), l));
    }

    let _ = ptx.send(prompt);
    let s = sess.clone();
    let l = listener;
    std::thread::spawn(move || work(s, spec, prx, l, on_session));
    Ok(())
}

/// Reads OpenCode's messages until it stops, then says so.
fn read_loop(key: &str, sess: Arc<Session>, out: impl BufRead, listener: Listener) {
    for line in out.lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let method = msg["method"].as_str();
        match (method, msg.get("id")) {
            // An answer to one of our requests.
            (None, Some(id)) => {
                if let Some(tx) = id.as_u64().and_then(|i| sess.pending.lock().unwrap().remove(&i)) {
                    let _ = tx.send(msg);
                }
            }
            (Some("session/update"), None) => {
                if sess.replaying.load(Ordering::SeqCst) {
                    continue;
                }
                let events = sess.translator.lock().unwrap().update(&msg["params"]["update"]);
                for e in events {
                    listener(e);
                }
            }
            (Some("session/request_permission"), Some(id)) => {
                let rid = format!(
                    "acp-{}",
                    match id {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    }
                );
                sess.requests.lock().unwrap().insert(rid.clone(), (id.clone(), msg["params"].clone()));
                for e in sess.translator.lock().unwrap().flush() {
                    listener(e);
                }
                listener(request_event(&rid, &msg["params"]));
            }
            // File system and terminal requests: we announced neither.
            (Some(_), Some(id)) => {
                let _ = sess.write(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } }));
            }
            _ => {}
        }
    }
    // Stopped: nothing waits any more.
    sess.pending.lock().unwrap().clear();
    sess.prompts.lock().unwrap().take();
    // Polled, not waited for with the lock held: a close must still reach
    // the process to kill it.
    let code = loop {
        match sess.child.lock().unwrap().try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {}
            Err(_) => break None,
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let failed = code.is_some_and(|c| c != 0);
    let was_busy = std::mem::take(&mut *sess.turns.lock().unwrap()).is_busy();
    let stderr = if failed || was_busy { sess.stderr.lock().unwrap().trim().to_string() } else { String::new() };
    let replaced = {
        let mut reg = sessions().lock().unwrap();
        if reg.get(key).is_some_and(|s| Arc::ptr_eq(s, &sess)) {
            reg.remove(key);
        }
        reg.contains_key(key)
    };
    // A newer OpenCode already runs for the key (this one was closed for a
    // new model, a new sign-in…): its turn is not this one's to end.
    if !replaced {
        listener(json!({ "type": "exited", "code": code, "stderr": stderr }));
    }
}

/// Sets the session up, then sends the prompts one after the other.
fn work(sess: Arc<Session>, spec: Spec, prompts: Receiver<String>, listener: Listener, on_session: Box<dyn Fn(&str) + Send>) {
    let fail = |message: String| {
        *sess.turns.lock().unwrap() = Turns::default();
        let auth = is_auth_error(&message);
        if auth {
            listener(json!({ "type": "auth_failed", "opencode": true }));
        }
        listener(json!({ "type": "result", "subtype": "error", "is_error": true, "result": message }));
    };
    let init = sess.call(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "snap-studio", "version": env!("CARGO_PKG_VERSION") },
        }),
        SETUP_TIMEOUT,
    );
    if let Err(e) = init {
        fail(e.to_string());
        return close_session(&sess);
    }
    let cwd = spec.cwd.to_string_lossy().to_string();
    let mcp = json!(spec.mcp_servers);
    let mut sid = None;
    if let Some(stored) = spec.session_id.as_deref() {
        sess.replaying.store(true, Ordering::SeqCst);
        let loaded = sess.call("session/load", json!({ "sessionId": stored, "cwd": cwd, "mcpServers": mcp }), SETUP_TIMEOUT);
        sess.replaying.store(false, Ordering::SeqCst);
        match loaded {
            Ok(_) => sid = Some(stored.to_string()),
            Err(e) => {
                eprintln!("[opencode] session {stored} not loaded, starting a new one: {e}");
                // Said: the model no longer remembers what was said before.
                listener(json!({ "type": "system", "subtype": "opencode_session_lost" }));
            }
        }
    }
    let new_session = sid.is_none();
    if new_session {
        match sess.call("session/new", json!({ "cwd": cwd, "mcpServers": mcp }), SETUP_TIMEOUT) {
            Ok(r) => match r["sessionId"].as_str() {
                Some(s) => {
                    sid = Some(s.to_string());
                }
                None => {
                    fail("OpenCode returned no session".into());
                    return close_session(&sess);
                }
            },
            Err(e) => {
                fail(e.to_string());
                return close_session(&sess);
            }
        }
    }
    let sid = sid.unwrap_or_default();
    // OpenCode 2 chooses the model as one of the session's options. It finds
    // Ollama's models in the background, maybe not yet: asked again then
    // (its own retry reloads the catalog without waiting for them).
    let select =
        || sess.call("session/set_config_option", json!({ "sessionId": sid, "configId": "model", "value": spec.model }), SETUP_TIMEOUT);
    let mut set = select();
    for _ in 0..if is_ollama(&spec.model) { OLLAMA_SELECT_TRIES } else { 0 } {
        if set.is_ok() {
            break;
        }
        std::thread::sleep(OLLAMA_SELECT_WAIT);
        set = select();
    }
    if let Err(e) = set {
        fail(format!("OpenCode could not select model {}: {e}", spec.model));
        return close_session(&sess);
    }
    if new_session {
        on_session(&sid);
    }

    while let Ok(text) = prompts.recv() {
        let started = Instant::now();
        let request = {
            let mut turns = sess.turns.lock().unwrap();
            let Some(queued) = turns.queued.checked_sub(1) else { break };
            turns.queued = queued;
            if turns.cancelled > 0 {
                turns.cancelled -= 1;
                drop(turns);
                listener(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true }));
                continue;
            }
            let request = sess.request("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }));
            turns.active = Some(sid.clone());
            sess.cancelling.store(false, Ordering::SeqCst);
            sess.turn_no.fetch_add(1, Ordering::SeqCst);
            request
        };
        let answer = request.and_then(|rx| {
            // As long as OpenCode runs: a turn has no time limit.
            rx.recv().map_err(|_| anyhow!(crate::t!("chat.opencode_exited")))
        });
        for e in sess.translator.lock().unwrap().flush() {
            listener(e);
        }
        // Requests left unanswered belong to the finished turn.
        sess.requests.lock().unwrap().clear();
        let usage = std::mem::take(&mut sess.translator.lock().unwrap().usage);
        let ms = started.elapsed().as_millis() as u64;
        sess.turns.lock().unwrap().active = None;
        match answer.and_then(rpc_result) {
            Ok(r) if r["stopReason"] == "cancelled" => listener(json!({
                "type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": ms, "usage": usage,
            })),
            Ok(r) if r["stopReason"] == "refusal" => listener(json!({
                "type": "result", "subtype": "error", "is_error": true, "duration_ms": ms, "result": crate::t!("chat.refused"),
            })),
            Ok(_) => listener(json!({ "type": "result", "subtype": "success", "is_error": false, "duration_ms": ms, "usage": usage })),
            // Stopped, and closed because the turn would not end: a stop.
            Err(_) if sess.cancelling.load(Ordering::SeqCst) => listener(json!({
                "type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": ms, "usage": usage,
            })),
            Err(e) => {
                let message = e.to_string();
                if is_auth_error(&message) {
                    listener(json!({ "type": "auth_failed", "opencode": true }));
                }
                listener(json!({ "type": "result", "subtype": "error", "is_error": true, "duration_ms": ms, "result": message }));
            }
        }
    }
}

/// Ends OpenCode, and returns once it has: closing its input stops it;
/// killed if it lingers. What its shell tool started ends with its group.
fn close_session(sess: &Arc<Session>) {
    sess.retired.store(true, Ordering::SeqCst);
    sess.prompts.lock().unwrap().take();
    // Dropping the pipe ends OpenCode's input.
    sess.stdin.lock().unwrap().take();
    let deadline = Instant::now() + CLOSE_GRACE;
    loop {
        let done = sess.child.lock().unwrap().try_wait().map(|r| r.is_some()).unwrap_or(true);
        if done {
            break;
        }
        if Instant::now() > deadline {
            let _ = sess.child.lock().unwrap().kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    kill_group(sess);
}

/// Ends what is left of OpenCode's process group: commands its shell tool
/// started.
fn kill_group(sess: &Session) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(sess.pid) {
        if pid > 1 {
            // SAFETY: a plain signal to the group OpenCode was started in.
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
    #[cfg(not(unix))]
    let _ = sess;
}

/// Sends a message to a running OpenCode; it waits its turn after the
/// current one.
pub fn prompt(key: &str, text: &str) -> Result<()> {
    let sess = session(key).ok_or_else(|| anyhow!(crate::t!("err.terminal_closed")))?;
    let tx = sess.prompts.lock().unwrap().clone().ok_or_else(|| anyhow!(crate::t!("err.terminal_closed")))?;
    let mut turns = sess.turns.lock().unwrap();
    tx.send(text.to_string()).map_err(|_| anyhow!(crate::t!("err.terminal_closed")))?;
    turns.queued += 1;
    Ok(())
}

/// Interrupts the current turn; OpenCode stays for the next message.
pub fn cancel(key: &str) -> Result<()> {
    let Some(sess) = session(key) else { return Ok(()) };
    // Waiting permission requests are answered "cancelled", as ACP asks.
    let waiting: Vec<(Value, Value)> = sess.requests.lock().unwrap().drain().map(|(_, v)| v).collect();
    for (id, _) in waiting {
        let _ = sess.write(&json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } }));
    }
    let mut turns = sess.turns.lock().unwrap();
    let Some(sid) = turns.active.as_ref() else {
        turns.cancelled = turns.queued.min(turns.cancelled + 1);
        return Ok(());
    };
    sess.cancelling.store(true, Ordering::SeqCst);
    let sent = sess.write(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": sid } }));
    drop(turns);
    // The same turn still going after the grace: OpenCode is closed, which
    // ends the turn as stopped; the next message loads the session again.
    let turn = sess.turn_no.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        std::thread::sleep(CANCEL_GRACE);
        let stuck = sess.turn_no.load(Ordering::SeqCst) == turn && sess.turns.lock().unwrap().active.is_some();
        if stuck && !sess.retired.load(Ordering::SeqCst) {
            eprintln!("[opencode] turn not stopped after {CANCEL_GRACE:?}: closing OpenCode");
            close_session(&sess);
        }
    });
    sent
}

/// The permission request waiting under `id`, as OpenCode sent it (tests).
#[cfg(test)]
pub fn request(key: &str, id: &str) -> Option<Value> {
    session(key)?.requests.lock().unwrap().get(id).map(|(_, p)| p.clone())
}

/// Answers a permission request.
pub fn answer(key: &str, id: &str, allow: bool, always: bool) -> Result<()> {
    let sess = session(key).ok_or_else(|| anyhow!(crate::t!("err.terminal_closed")))?;
    let (rpc_id, params) = sess.requests.lock().unwrap().remove(id).ok_or_else(|| anyhow!(crate::t!("err.request_gone")))?;
    let outcome = match chosen_option(&params, allow, always) {
        Some(option) => json!({ "outcome": "selected", "optionId": option }),
        None => json!({ "outcome": "cancelled" }),
    };
    sess.write(&json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "outcome": outcome } }))
}

/// Marks a conversation's OpenCode as closing: a message sent right after
/// starts a new one.
pub fn retire(key: &str) {
    if let Some(s) = sessions().lock().unwrap().get(key) {
        s.retired.store(true, Ordering::SeqCst);
    }
}

/// Ends a conversation's OpenCode, and returns once it has. Nothing is
/// lost: the next message loads the session again.
pub fn close(key: &str) {
    let sess = sessions().lock().unwrap().remove(key);
    if let Some(s) = sess {
        close_session(&s);
    }
}

/// Ends every OpenCode — when the app closes.
pub fn close_all() {
    let all: Vec<Arc<Session>> = sessions().lock().unwrap().drain().map(|(_, s)| s).collect();
    for s in all {
        s.retired.store(true, Ordering::SeqCst);
        let _ = s.child.lock().unwrap().kill();
        kill_group(&s);
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn ollama_models_are_those_with_tools_as_opencode_names_them() {
        let tags = json!({ "models": [{ "model": "qwen3:8b" }, { "model": "" }, { "model": "llama3.2:latest" }, { "model": "bad name" }] });
        assert_eq!(ollama_tag_names(&tags), vec!["llama3.2:latest", "qwen3:8b"]);
        assert_eq!(ollama_tag_names(&json!({})), Vec::<String>::new());
        assert!(ollama_usable(&json!({ "capabilities": ["completion", "tools"] })));
        assert!(!ollama_usable(&json!({ "capabilities": ["completion"] })), "no tools: nothing written, nothing exported");
        assert!(!ollama_usable(&json!({ "capabilities": ["embedding"] })));
        assert!(!ollama_usable(&json!({})));
        // OpenCode's own Ollama models (tools or not) give way to ours.
        let merged =
            merge_models(vec!["opencode/big-pickle".into(), "ollama/gemma:2b".into()], vec!["ollama/qwen3:8b".into(), "ollama/a:1".into()]);
        assert_eq!(merged, vec!["ollama/a:1", "ollama/qwen3:8b", "opencode/big-pickle"]);
    }

    #[test]
    fn a_key_is_imported_as_opencode_exports_it() {
        let entry = key_import("cred_x", "google", "k-123");
        assert_eq!(
            entry,
            json!([{ "id": "cred_x", "integrationID": "google", "label": "Snap Studio", "active": true, "value": { "type": "key", "key": "k-123" } }])
        );
        assert!(set_key("bad provider", "k").is_err());
        assert!(set_key("google", "  ").is_err());
    }

    use super::*;

    #[test]
    fn text_streams_then_arrives_whole() {
        let mut t = Translator::default();
        let a =
            t.update(&(json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m1", "content": { "type": "text", "text": "Hel" } })));
        assert_eq!(a[0]["event"]["type"], "message_start");
        assert_eq!(a[1]["event"]["delta"]["text"], "Hel");
        let b =
            t.update(&(json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m1", "content": { "type": "text", "text": "lo" } })));
        assert_eq!(b.len(), 1, "no new message_start within a message");
        let done = t.flush();
        assert_eq!(done[0]["type"], "assistant");
        assert_eq!(done[0]["message"]["content"][0]["text"], "Hello");
        assert!(t.flush().is_empty(), "delivered once");
    }

    #[test]
    fn a_new_message_delivers_the_previous_one() {
        let mut t = Translator::default();
        t.update(&json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m1", "content": { "type": "text", "text": "one" } }));
        let out =
            t.update(&json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m2", "content": { "type": "text", "text": "two" } }));
        assert_eq!(out[0]["type"], "assistant");
        assert_eq!(out[0]["message"]["content"][0]["text"], "one");
        assert_eq!(out[1]["event"]["type"], "message_start");
    }

    #[test]
    fn thoughts_and_commands_are_not_shown() {
        let mut t = Translator::default();
        assert!(t.update(&json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "hmm" } })).is_empty());
        assert!(t.update(&json!({ "sessionUpdate": "available_commands_update", "availableCommands": [] })).is_empty());
    }

    /// The order OpenCode 1.19 really sends a shell command in.
    #[test]
    fn a_tool_shows_with_its_input_then_its_result() {
        let mut t = Translator::default();
        t.update(&json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m1", "content": { "type": "text", "text": "Listing." } }));
        let pending = t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "bash", "kind": "execute", "status": "pending", "rawInput": { "cwd": "/w" } }));
        assert!(pending.is_empty(), "no input yet: nothing to show");
        let running = t.update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress", "kind": "execute", "title": "ls", "rawInput": { "command": "ls", "cwd": "/w" } }));
        assert_eq!(running[0]["message"]["content"][0]["text"], "Listing.", "text before the tool is delivered first");
        let tool = &running[1]["message"]["content"][0];
        assert_eq!(tool["type"], "tool_use");
        assert_eq!(tool["name"], "Bash", "named by the first title, not by the command");
        assert_eq!(tool["input"], json!({ "command": "ls" }));
        let done = t.update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "title": "ls", "content": [{ "type": "content", "content": { "type": "text", "text": "a.txt\n" } }] }));
        assert_eq!(done.len(), 1, "the tool is shown once");
        let r = &done[0]["message"]["content"][0];
        assert_eq!(r["type"], "tool_result");
        assert_eq!(r["tool_use_id"], "c1");
        assert_eq!(r["content"], "a.txt\n");
        assert_eq!(r["is_error"], false);
    }

    #[test]
    fn a_write_names_its_file_and_a_failure_is_an_error() {
        let mut t = Translator::default();
        t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "w", "title": "write", "kind": "edit", "status": "pending", "rawInput": {} }));
        let run = t.update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "w", "status": "in_progress", "rawInput": { "filePath": "/w/a.py", "content": "x" } }));
        assert_eq!(run[0]["message"]["content"][0]["name"], "Write");
        assert_eq!(run[0]["message"]["content"][0]["input"]["file_path"], "/w/a.py");
        let failed = t.update(
            &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "w", "status": "failed", "rawOutput": { "error": "denied" } }),
        );
        assert_eq!(failed[0]["message"]["content"][0]["is_error"], true);
        assert_eq!(failed[0]["message"]["content"][0]["content"], "denied");
    }

    #[test]
    fn a_tool_finishing_at_once_still_shows() {
        let mut t = Translator::default();
        let out = t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "r", "title": "read", "kind": "read", "status": "completed", "rawInput": { "filePath": "/w/a" }, "rawOutput": { "output": "data" } }));
        assert_eq!(out[0]["message"]["content"][0]["name"], "Read");
        assert_eq!(out[1]["message"]["content"][0]["content"], "data");
    }

    #[test]
    fn long_results_are_capped() {
        let mut t = Translator::default();
        let big = "x".repeat(30_000);
        let out = t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "b", "title": "bash", "kind": "execute", "status": "completed", "rawInput": { "command": "yes" }, "rawOutput": { "output": big } }));
        assert!(out[1]["message"]["content"][0]["content"].as_str().unwrap().chars().count() <= 20_001);
    }

    /// A real request of OpenCode 1.19, for `date`.
    #[test]
    fn a_permission_request_is_a_card_with_its_options() {
        let params = json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t", "title": "date", "kind": "execute", "status": "pending", "locations": [], "rawInput": { "command": "date" } },
            "options": [
                { "optionId": "once", "kind": "allow_once", "name": "Allow once" },
                { "optionId": "always", "kind": "allow_always", "name": "Always allow" },
                { "optionId": "reject", "kind": "reject_once", "name": "Reject" },
            ],
        });
        let e = request_event("acp-7", &params);
        assert_eq!(e["type"], "control_request");
        assert_eq!(e["request"]["tool_name"], "Bash");
        assert_eq!(e["request"]["input"]["command"], "date");
        assert_eq!(e["request"]["can_always"], false, "a command: never always");
        assert_eq!(chosen_option(&params, true, false).as_deref(), Some("once"));
        assert_eq!(chosen_option(&params, true, true).as_deref(), Some("once"), "a command: once, even asked always");
        assert_eq!(chosen_option(&params, false, true).as_deref(), Some("reject"));
        // Other tools may still be allowed always.
        let mut web = params.clone();
        web["toolCall"] = json!({ "toolCallId": "w", "name": "webfetch", "kind": "fetch", "status": "pending", "rawInput": { "url": "https://example.com" } });
        assert_eq!(request_event("acp-8", &web)["request"]["can_always"], true);
        assert_eq!(chosen_option(&web, true, true).as_deref(), Some("always"));
        let only_once = json!({ "options": [{ "optionId": "o", "kind": "allow_once" }] });
        assert_eq!(chosen_option(&only_once, true, true).as_deref(), Some("o"), "always falls back to once");
        assert_eq!(chosen_option(&only_once, false, false), None, "no way to refuse: cancelled");
    }

    #[test]
    fn the_config_asks_before_commands_and_the_web_and_refuses_outside() {
        let c = config();
        assert!(c.get("model").is_none(), "chosen over ACP");
        assert_eq!(c["permission"]["edit"], "allow");
        assert_eq!(c["permission"]["bash"], "ask");
        assert_eq!(c["permission"]["webfetch"], "ask");
        assert_eq!(c["permission"]["external_directory"], "deny", "outside the workspace: refused");
    }

    #[test]
    fn snappy_gets_the_app_tools_only() {
        let c = snappy_config();
        let rules = c["permissions"].as_array().unwrap();
        assert_eq!(rules[0], json!({ "action": "*", "resource": "*", "effect": "deny" }), "OpenCode's own tools refused");
        assert!(rules.iter().any(|r| r["action"] == "snap-studio_*" && r["effect"] == "allow"));
    }

    /// The order OpenCode 2.4 sends a file read in: the tool named, a title
    /// for the call, the file as `path`.
    #[test]
    fn opencode_2_names_its_tools() {
        let mut t = Translator::default();
        t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "r1", "name": "read", "title": "a.txt", "kind": "read", "status": "pending", "locations": [], "rawInput": { "path": "/w/a.txt" } }));
        let running = t.update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "status": "in_progress", "kind": "read", "title": "a.txt", "locations": [], "rawInput": { "path": "/w/a.txt" } }));
        let tool = &running[0]["message"]["content"][0];
        assert_eq!(tool["name"], "Read");
        assert_eq!(tool["input"], json!({ "file_path": "/w/a.txt" }));
        t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "s1", "name": "shell", "title": "ls -la", "kind": "execute", "status": "pending", "locations": [], "rawInput": { "command": "ls -la", "cwd": "/w" } }));
        let shell = t.update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "s1", "status": "in_progress", "kind": "execute", "title": "ls -la", "locations": [] }));
        assert_eq!(shell[0]["message"]["content"][0]["name"], "Bash", "named by `name`, not by the command");
        t.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "m1", "name": "snap-studio_memory_read", "title": "snap-studio_memory_read", "kind": "other", "status": "pending", "locations": [], "rawInput": {} }));
        let mcp = t.update(
            &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "m1", "status": "completed", "locations": [], "content": [] }),
        );
        assert_eq!(mcp[0]["message"]["content"][0]["name"], "mcp__snap-studio__memory_read", "as Claude names the app's tools");
        let ask = request_event(
            "acp-1",
            &json!({ "toolCall": { "toolCallId": "s2", "name": "shell", "title": "rm -rf build", "kind": "execute", "rawInput": { "command": "rm -rf build" } }, "options": [] }),
        );
        assert_eq!(ask["request"]["tool_name"], "Bash");
    }

    #[test]
    fn a_retry_is_said_and_usage_keeps_the_amount() {
        let mut t = Translator::default();
        let retry = t.update(&json!({
            "sessionUpdate": "session_info_update",
            "_meta": { "opencode/retry": { "attempt": 2, "nextRetryAt": "2026-12-02T15:00:00.000Z", "error": { "type": "provider.rate-limit", "message": "Rate limit exceeded\nmore" } } },
        }));
        assert_eq!(retry[0]["type"], "system");
        assert_eq!(retry[0]["subtype"], "opencode_retry");
        assert_eq!(retry[0]["attempt"], 2);
        assert_eq!(retry[0]["error"], "Rate limit exceeded");
        assert!(
            t.update(&json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": null } })).is_empty(),
            "a retry cleared"
        );
        assert!(t.update(&json!({ "sessionUpdate": "session_info_update", "title": "x" })).is_empty());
        t.update(&json!({ "sessionUpdate": "usage_update", "used": 1200, "size": 200000, "cost": { "amount": 0.01, "currency": "USD" } }));
        assert_eq!(t.usage, json!({ "used": 1200, "size": 200000, "cost": 0.01 }));
    }

    #[test]
    fn models_are_read_one_per_line() {
        let out = "opencode/big-pickle\nopenai/gpt-5.1\n\nWarning: cache refreshed\nopenrouter/meta/llama-4\n";
        assert_eq!(parse_models(out), vec!["opencode/big-pickle", "openai/gpt-5.1", "openrouter/meta/llama-4"]);
    }

    #[test]
    fn sign_in_errors_are_recognized() {
        assert!(is_auth_error("401 Unauthorized"));
        assert!(is_auth_error("Invalid API key provided"));
        assert!(!is_auth_error("model overloaded, retry later"));
    }

    /// A fake `opencode acp`: a script that answers as OpenCode does.
    #[cfg(unix)]
    fn fake_opencode(dir: &std::path::Path) -> PathBuf {
        let script = r#"#!/usr/bin/env python3
import json, sys
def out(m):
    sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
pending = None
model = None
tries = {}
for line in sys.stdin:
    m = json.loads(line)
    meth, i = m.get("method"), m.get("id")
    if meth == "initialize":
        out({"jsonrpc": "2.0", "id": i, "result": {"protocolVersion": 1}})
    elif meth == "session/load":
        out({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "old", "update": {"sessionUpdate": "agent_message_chunk", "messageId": "h", "content": {"type": "text", "text": "HISTORY"}}}})
        if m["params"]["sessionId"] == "old":
            out({"jsonrpc": "2.0", "id": i, "result": {}})
        else:
            out({"jsonrpc": "2.0", "id": i, "error": {"code": -32002, "message": "Resource not found"}})
    elif meth == "session/new":
        out({"jsonrpc": "2.0", "id": i, "result": {"sessionId": "ses_new"}})
    elif meth == "session/set_config_option" and m["params"]["configId"] == "model":
        requested = m["params"]["value"]
        tries[requested] = tries.get(requested, 0) + 1
        if requested == "openai/unavailable" or (requested == "ollama/late:1" and tries[requested] < 3):
            out({"jsonrpc": "2.0", "id": i, "error": {"code": -32602, "message": "Model unavailable"}})
        else:
            model = requested
            out({"jsonrpc": "2.0", "id": i, "result": {}})
    elif meth == "session/prompt":
        pending = i
        text = m["params"]["prompt"][0]["text"]
        if text == "ask":
            out({"jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {"sessionId": "s", "toolCall": {"toolCallId": "t", "title": "date", "kind": "execute", "rawInput": {"command": "date"}}, "options": [{"optionId": "once", "kind": "allow_once"}, {"optionId": "reject", "kind": "reject_once"}]}})
        elif text == "long":
            pass
        else:
            out({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk", "messageId": "m", "content": {"type": "text", "text": "pong " + text + (" @" + model if model else "")}}}})
            out({"jsonrpc": "2.0", "id": i, "result": {"stopReason": "end_turn"}})
    elif meth == "session/cancel":
        out({"jsonrpc": "2.0", "id": pending, "result": {"stopReason": "cancelled"}})
    elif i == "p1":
        chosen = m["result"]["outcome"].get("optionId", "cancelled")
        out({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk", "messageId": "a", "content": {"type": "text", "text": "chose " + chosen}}}})
        out({"jsonrpc": "2.0", "id": pending, "result": {"stopReason": "end_turn"}})
"#;
        let p = dir.join("opencode");
        std::fs::write(&p, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    fn wait_for(got: &Mutex<Vec<Value>>, cond: impl Fn(&[Value]) -> bool) {
        let t = Instant::now();
        while !cond(&got.lock().unwrap()) {
            assert!(t.elapsed() < Duration::from_secs(20), "timed out: {:?}", got.lock().unwrap());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn texts(got: &[Value]) -> Vec<String> {
        got.iter()
            .filter(|e| e["type"] == "assistant")
            .filter_map(|e| e["message"]["content"][0]["text"].as_str().map(String::from))
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_session_runs_turns_permissions_cancels_and_resumes() {
        if crate::util::which("python3").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("snapstudio-opencode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = fake_opencode(&dir);
        let got = Arc::new(Mutex::new(Vec::<Value>::new()));
        let sink = got.clone();
        let listener: Listener = Arc::new(move |e| sink.lock().unwrap().push(e));
        let ids = Arc::new(Mutex::new(Vec::<String>::new()));
        let ids2 = ids.clone();
        let spec = |sid: Option<&str>, model: &str| Spec {
            key: "oc-test".into(),
            program: program.clone(),
            cwd: dir.clone(),
            session_id: sid.map(String::from),
            model: model.into(),
            config: config(),
            mcp_servers: Vec::new(),
            envs: Vec::new(),
        };

        // A stored session that no longer exists: a new one, kept.
        start(
            spec(Some("gone"), "opencode/big-pickle"),
            "hi".into(),
            listener.clone(),
            Box::new(move |s| ids2.lock().unwrap().push(s.to_string())),
        )
        .unwrap();
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "result"));
        assert_eq!(*ids.lock().unwrap(), vec!["ses_new".to_string()]);
        assert_eq!(texts(&got.lock().unwrap()), vec!["pong hi @opencode/big-pickle"], "the failed load's history is not shown");
        assert!(got.lock().unwrap().iter().any(|x| x["subtype"] == "opencode_session_lost"), "the lost session is said");
        assert!(!is_busy("oc-test"));

        // A permission card, answered.
        prompt("oc-test", "ask").unwrap();
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "control_request"));
        let rid = got.lock().unwrap().iter().find(|x| x["type"] == "control_request").unwrap()["request_id"].as_str().unwrap().to_string();
        assert!(request("oc-test", &rid).is_some());
        answer("oc-test", &rid, true, false).unwrap();
        wait_for(&got, |e| e.iter().filter(|x| x["type"] == "result").count() == 2);
        assert!(texts(&got.lock().unwrap()).contains(&"chose once".to_string()));

        // Interrupted.
        prompt("oc-test", "long").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        cancel("oc-test").unwrap();
        wait_for(&got, |e| e.iter().filter(|x| x["type"] == "result").count() == 3);
        assert_eq!(got.lock().unwrap().iter().filter(|x| x["type"] == "result").last().unwrap()["subtype"], "error_during_execution");

        close("oc-test");
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "exited"));
        assert!(!is_open("oc-test"));

        // Resumed: the stored session is loaded, its replay not shown again,
        // and the model chosen since applies to it.
        got.lock().unwrap().clear();
        start(spec(Some("old"), "openai/gpt-5"), "again".into(), listener.clone(), Box::new(|_| panic!("no new session"))).unwrap();
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "result"));
        assert_eq!(texts(&got.lock().unwrap()), vec!["pong again @openai/gpt-5"]);
        close("oc-test");
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "exited"));

        // An Ollama model OpenCode finds late: asked again until it is there.
        got.lock().unwrap().clear();
        start(spec(None, "ollama/late:1"), "local".into(), listener.clone(), Box::new(|_| {})).unwrap();
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "result"));
        assert_eq!(texts(&got.lock().unwrap()), vec!["pong local @ollama/late:1"]);
        close("oc-test");
        wait_for(&got, |e| e.iter().any(|x| x["type"] == "exited"));

        // A refused model must fail the turn before sending the prompt.
        for sid in [None, Some("old")] {
            got.lock().unwrap().clear();
            start(
                spec(sid, "openai/unavailable"),
                "unsent".into(),
                listener.clone(),
                Box::new(|_| panic!("do not keep a session with a refused model")),
            )
            .unwrap();
            wait_for(&got, |e| e.iter().any(|x| x["type"] == "exited"));
            let events = got.lock().unwrap();
            let result = events.iter().find(|x| x["type"] == "result").unwrap();
            assert_eq!(result["is_error"], true);
            assert!(result["result"].as_str().unwrap().contains("Model unavailable"));
            assert!(texts(&events).is_empty());
        }
    }

    /// Against a real OpenCode and its free model (network):
    /// `OPENCODE_BIN=… cargo test --lib real_opencode -- --ignored`.
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn real_opencode_answers_and_asks_before_a_command() {
        let program = std::env::var_os("OPENCODE_BIN").map(PathBuf::from).or_else(program).expect("no opencode");
        let dir = std::env::temp_dir().join(format!("snapstudio-real-opencode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let got = Arc::new(Mutex::new(Vec::<Value>::new()));
        let sink = got.clone();
        let listener: Listener = Arc::new(move |e| sink.lock().unwrap().push(e));
        let spec = Spec {
            key: "oc-real".into(),
            program,
            cwd: dir.clone(),
            session_id: None,
            model: "opencode/big-pickle".into(),
            config: config(),
            mcp_servers: Vec::new(),
            envs: Vec::new(),
        };
        start(spec, "Reply with the single word: pong".into(), listener, Box::new(|_| {})).unwrap();
        let wait = |n: usize| {
            let t = Instant::now();
            while got.lock().unwrap().iter().filter(|x| x["type"] == "result").count() < n {
                assert!(t.elapsed() < Duration::from_secs(180), "{:#?}", got.lock().unwrap());
                if let Some(rid) = got
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|x| x["type"] == "control_request")
                    .filter_map(|x| x["request_id"].as_str())
                    .map(String::from)
                    .find(|r| request("oc-real", r).is_some())
                {
                    answer("oc-real", &rid, true, false).unwrap();
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        wait(1);
        let first = got.lock().unwrap().clone();
        eprintln!("{}", serde_json::to_string_pretty(&first).unwrap());
        assert!(texts(&first).join(" ").to_lowercase().contains("pong"));
        prompt("oc-real", "Run the shell command `echo snapstudio-ok` and tell me its output.").unwrap();
        wait(2);
        let all = got.lock().unwrap().clone();
        eprintln!("{}", serde_json::to_string_pretty(&all[first.len()..]).unwrap());
        assert!(all.iter().any(|x| x["type"] == "control_request"), "the command asked first");
        assert!(all.iter().any(|x| x["message"]["content"][0]["type"] == "tool_result"));
        close("oc-real");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
