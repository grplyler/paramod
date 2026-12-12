//! Chat agent: Claude with the engine tool registry. CONTRACT (T0): signatures fixed, bodies owned
//! by the AI thread.
//!
//! Talks to the Messages API over raw HTTP (no Rust SDK exists): streaming SSE, a manual
//! tool-use loop, prompt caching on system + tools. The transport is a trait so tests can feed a
//! canned SSE stream.
mod prompt;
mod sse;

use base64::Engine as _;
use pm_engine::SharedEngine;
use pm_engine::tools::{self, ToolOutput};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Cursor};
use std::sync::atomic::{AtomicBool, Ordering};

pub use prompt::system_prompt;

pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2026-10-21";
const MAX_TOKENS: u32 = 32_000;
/// Model round-trips per user turn (bounds runaway tool loops).
const MAX_STEPS: usize = 40;

#[derive(Clone, Debug)]
pub struct AiConfig {
    /// From ANTHROPIC_API_KEY or the settings file; `None` = chat disabled with a hint.
    pub api_key: Option<String>,
    pub model: String,
    pub base_url: String,
}

impl AiConfig {
    /// Read env + ~/.config/paramod/settings.toml. Env wins over the file.
    ///
    /// Env: `ANTHROPIC_API_KEY`, `PARAMOD_MODEL`, `ANTHROPIC_BASE_URL`.
    /// File keys: `api_key`, `model`, `base_url`.
    pub fn load() -> Self {
        let file = std::env::var_os("HOME")
            .map(|h| std::path::PathBuf::from(h).join(".config/paramod/settings.toml"))
            .and_then(|p| std::fs::read_to_string(p).ok());
        Self::from_sources(&|k| std::env::var(k).ok(), file.as_deref())
    }

    /// Pure form of [`AiConfig::load`] for tests: `env` looks up a variable, `settings` is the
    /// settings file text.
    pub fn from_sources(env: &dyn Fn(&str) -> Option<String>, settings: Option<&str>) -> Self {
        let file: toml::Table = settings.and_then(|s| s.parse().ok()).unwrap_or_default();
        let from_file = |k: &str| file.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let from_env = |k: &str| env(k).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        Self {
            api_key: from_env("ANTHROPIC_API_KEY").or_else(|| from_file("api_key")),
            model: from_env("PARAMOD_MODEL").or_else(|| from_file("model")).unwrap_or_else(|| DEFAULT_MODEL.into()),
            base_url: from_env("ANTHROPIC_BASE_URL")
                .or_else(|| from_file("base_url"))
                .unwrap_or_else(|| DEFAULT_BASE_URL.into()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ChatEvent {
    /// Streamed assistant text.
    Text(String),
    ToolStart { id: String, name: String, input: String },
    ToolEnd { id: String, ok: bool, summary: String },
    /// Turn finished.
    Done,
    Error(String),
}

/// How requests reach the API. The real one is HTTP; tests supply canned streams.
pub trait Transport: Send {
    /// POST the request body; return the response body reader (an SSE stream) or an error text.
    fn post(&mut self, config: &AiConfig, body: &Value) -> Result<Box<dyn BufRead>, String>;
}

struct HttpTransport {
    agent: ureq::Agent,
}

impl HttpTransport {
    fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(std::time::Duration::from_secs(20)))
            .build()
            .into();
        Self { agent }
    }
}

impl Transport for HttpTransport {
    fn post(&mut self, config: &AiConfig, body: &Value) -> Result<Box<dyn BufRead>, String> {
        let key = config.api_key.as_deref().ok_or("no API key set")?;
        let url = format!("{}/v1/messages", config.base_url.trim_end_matches('/'));
        let mut req = self
            .agent
            .post(&url)
            .header("content-type", "application/json")
            .header("x-api-key", key)
            .header("anthropic-version", API_VERSION);
        if uses_fallbacks(config) {
            req = req.header("anthropic-beta", "server-side-fallback-2026-07-01");
        }
        let resp = req.send(body.to_string().as_str()).map_err(|e| format!("request failed: {e}"))?;
        let status = resp.status().as_u16();
        let mut body = resp.into_body();
        if !(200..300).contains(&status) {
            let text = body.read_to_string().unwrap_or_default();
            return Err(api_error_text(status, &text));
        }
        Ok(Box::new(BufReader::new(body.into_with_config().limit(u64::MAX).reader())))
    }
}

/// Server-side refusal fallbacks: on for the models and host that support them.
fn uses_fallbacks(config: &AiConfig) -> bool {
    config.base_url.trim_end_matches('/') == DEFAULT_BASE_URL
        && ["claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5", "claude-fable-5"].iter().any(|m| config.model.starts_with(m))
}

fn api_error_text(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| body.chars().take(300).collect());
    match status {
        401 | 403 => format!("the API rejected the key (HTTP {status}): {detail}"),
        429 => format!("rate limited (HTTP 429), try again shortly: {detail}"),
        529 => format!("the API is overloaded (HTTP 529), try again shortly: {detail}"),
        _ => format!("API error (HTTP {status}): {detail}"),
    }
}

/// One conversation. Keeps history across turns.
pub struct ChatSession {
    pub config: AiConfig,
    history: Vec<Value>,
    transport: Box<dyn Transport>,
    system: String,
}

impl ChatSession {
    pub fn new(config: AiConfig) -> Self {
        Self::with_transport(config, Box::new(HttpTransport::new()))
    }

    /// Session over a custom transport (tests, proxies).
    pub fn with_transport(config: AiConfig, transport: Box<dyn Transport>) -> Self {
        Self { config, history: vec![], transport, system: prompt::system_prompt() }
    }

    /// The Messages API request for the current history.
    fn request_body(&self, specs: &[tools::ToolSpec]) -> Value {
        let mut tool_defs: Vec<Value> = specs
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                    "eager_input_streaming": true,
                })
            })
            .collect();
        // Breakpoint on the last tool: tools render first, so they cache even without the system block.
        if let Some(last) = tool_defs.last_mut() {
            last["cache_control"] = json!({"type": "ephemeral"});
        }
        let mut body = json!({
            "model": self.config.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": [{"type": "text", "text": self.system, "cache_control": {"type": "ephemeral"}}],
            "messages": self.history,
            // Auto-places a breakpoint on the last block so each tool-loop step reads the prior prefix.
            "cache_control": {"type": "ephemeral"},
        });
        if !tool_defs.is_empty() {
            body["tools"] = Value::Array(tool_defs);
        }
        if uses_fallbacks(&self.config) {
            body["fallbacks"] = json!("default");
        }
        body
    }

    /// Run one user turn to completion (blocking; call from a background thread). The agent loop
    /// calls engine tools until the model stops; `on_event` gets streamed text and tool activity.
    /// `cancel` is polled between stream chunks.
    pub fn send(&mut self, user: &str, engine: &SharedEngine, cancel: &AtomicBool, on_event: &mut dyn FnMut(ChatEvent)) {
        if self.config.api_key.is_none() {
            on_event(ChatEvent::Error(
                "no API key: set ANTHROPIC_API_KEY or add api_key = \"...\" to ~/.config/paramod/settings.toml".into(),
            ));
            on_event(ChatEvent::Done);
            return;
        }
        let start = self.history.len();
        self.history.push(json!({"role": "user", "content": [{"type": "text", "text": user}]}));
        match self.run_loop(engine, cancel, on_event) {
            Ok(()) => {}
            Err(err) => {
                // Drop the unfinished turn so history stays valid (no dangling tool_use).
                self.history.truncate(start);
                if let Some(msg) = err {
                    on_event(ChatEvent::Error(msg));
                }
            }
        }
        on_event(ChatEvent::Done);
    }

    /// `Err(None)` = cancelled, `Err(Some(msg))` = failed.
    fn run_loop(&mut self, engine: &SharedEngine, cancel: &AtomicBool, on_event: &mut dyn FnMut(ChatEvent)) -> Result<(), Option<String>> {
        let specs = tools::list();
        for _ in 0..MAX_STEPS {
            if cancel.load(Ordering::Relaxed) {
                return Err(None);
            }
            let body = self.request_body(&specs);
            let mut reader = self.transport.post(&self.config, &body).map_err(Some)?;
            let turn = sse::read_turn(&mut *reader, cancel, on_event).map_err(|e| match e {
                sse::StreamError::Cancelled => None,
                sse::StreamError::Message(m) => Some(m),
            })?;
            drop(reader);
            match turn.stop_reason.as_str() {
                "refusal" => return Err(Some("the model declined this request (safety refusal)".into())),
                "max_tokens" => return Err(Some("the reply was cut off at the output limit; try a smaller request".into())),
                _ => {}
            }
            // Empty text blocks are invalid when replayed.
            let content: Vec<Value> =
                turn.content.iter().filter(|b| !(b["type"] == "text" && b["text"].as_str().is_none_or(str::is_empty))).cloned().collect();
            let calls: Vec<&Value> = turn.content.iter().filter(|b| b["type"] == "tool_use").collect();
            if !content.is_empty() {
                self.history.push(json!({"role": "assistant", "content": content}));
            }
            if calls.is_empty() {
                if turn.stop_reason == "pause_turn" {
                    continue;
                }
                return Ok(());
            }
            let mut results = Vec::with_capacity(calls.len());
            for call in calls {
                if cancel.load(Ordering::Relaxed) {
                    return Err(None);
                }
                let id = call["id"].as_str().unwrap_or_default().to_string();
                let name = call["name"].as_str().unwrap_or_default();
                let out = if turn.bad_inputs.contains(&id) {
                    ToolOutput { text: "the tool input was not valid JSON (it may have been truncated); call the tool again with a complete JSON object".into(), is_error: true, ..Default::default() }
                } else {
                    tools::call(engine, name, &call["input"])
                };
                on_event(ChatEvent::ToolEnd { id: id.clone(), ok: !out.is_error, summary: summarize(&out) });
                results.push(tool_result_block(&id, &out));
            }
            self.history.push(json!({"role": "user", "content": results}));
        }
        Err(Some(format!("stopped after {MAX_STEPS} tool rounds without finishing")))
    }

    pub fn clear(&mut self) {
        self.history.clear();
    }
}

fn summarize(out: &ToolOutput) -> String {
    let first = out.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let mut s: String = first.chars().take(160).collect();
    if first.chars().count() > 160 {
        s.push('…');
    }
    if out.image_png.is_some() {
        s = if s.is_empty() { "image".into() } else { format!("{s} (+image)") };
    }
    if s.is_empty() { if out.is_error { "error".into() } else { "ok".into() } } else { s }
}

fn tool_result_block(id: &str, out: &ToolOutput) -> Value {
    let content = match &out.image_png {
        Some(png) => {
            let mut parts = Vec::new();
            if !out.text.is_empty() {
                parts.push(json!({"type": "text", "text": out.text}));
            }
            parts.push(json!({"type": "image", "source": {
                "type": "base64",
                "media_type": "image/png",
                "data": base64::engine::general_purpose::STANDARD.encode(png),
            }}));
            Value::Array(parts)
        }
        None if out.text.is_empty() => Value::String("(no output)".into()),
        None => Value::String(out.text.clone()),
    };
    let mut block = json!({"type": "tool_result", "tool_use_id": id, "content": content});
    if out.is_error {
        block["is_error"] = json!(true);
    }
    block
}

/// Canned-stream transport for tests: each `post` pops the next SSE body.
#[doc(hidden)]
pub struct ScriptedTransport {
    pub responses: std::collections::VecDeque<Result<String, String>>,
    pub requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Transport for ScriptedTransport {
    fn post(&mut self, _config: &AiConfig, body: &Value) -> Result<Box<dyn BufRead>, String> {
        self.requests.lock().unwrap().push(body.clone());
        match self.responses.pop_front() {
            Some(Ok(sse)) => Ok(Box::new(Cursor::new(sse.into_bytes()))),
            Some(Err(e)) => Err(e),
            None => Err("no scripted response".into()),
        }
    }
}

#[cfg(test)]
mod tests;
