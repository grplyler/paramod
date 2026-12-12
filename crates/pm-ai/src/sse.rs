//! Parse one streamed Messages API response (Server-Sent Events) into content blocks.
use crate::ChatEvent;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};

/// One finished assistant turn from the model.
#[derive(Debug, Default)]
pub struct Turn {
    /// Raw content blocks, ready to be replayed in history (thinking blocks included, unchanged).
    pub content: Vec<Value>,
    pub stop_reason: String,
    /// `tool_use` ids whose streamed input was not valid JSON (truncated); input is `{}`.
    pub bad_inputs: Vec<String>,
}

#[derive(Debug)]
pub enum StreamError {
    Cancelled,
    Message(String),
}

/// Read SSE lines until `message_stop`. Emits `Text` as it streams and `ToolStart` when a tool
/// call's input is complete. `cancel` is polled between lines.
pub fn read_turn(
    reader: &mut dyn BufRead,
    cancel: &AtomicBool,
    on_event: &mut dyn FnMut(ChatEvent),
) -> Result<Turn, StreamError> {
    let mut blocks: BTreeMap<usize, Value> = BTreeMap::new();
    let mut partial: BTreeMap<usize, String> = BTreeMap::new();
    let mut turn = Turn::default();
    let mut stopped = false;
    let mut line = String::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(StreamError::Cancelled);
        }
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| StreamError::Message(format!("stream read failed: {e}")))?;
        if n == 0 {
            break;
        }
        let Some(data) = line.trim_end().strip_prefix("data:") else { continue };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<Value>(data) else { continue };
        let index = ev["index"].as_u64().unwrap_or(0) as usize;
        match ev["type"].as_str().unwrap_or("") {
            "content_block_start" => {
                let mut b = ev["content_block"].clone();
                if b["type"] == "tool_use" {
                    b["input"] = json!({});
                }
                blocks.insert(index, b);
            }
            "content_block_delta" => {
                let d = &ev["delta"];
                let Some(b) = blocks.get_mut(&index) else { continue };
                match d["type"].as_str().unwrap_or("") {
                    "text_delta" => {
                        let t = d["text"].as_str().unwrap_or("");
                        let cur = b["text"].as_str().unwrap_or("").to_string() + t;
                        b["text"] = Value::String(cur);
                        if !t.is_empty() {
                            on_event(ChatEvent::Text(t.to_string()));
                        }
                    }
                    "input_json_delta" => {
                        partial.entry(index).or_default().push_str(d["partial_json"].as_str().unwrap_or(""));
                    }
                    "thinking_delta" => {
                        let cur = b["thinking"].as_str().unwrap_or("").to_string() + d["thinking"].as_str().unwrap_or("");
                        b["thinking"] = Value::String(cur);
                    }
                    "signature_delta" => {
                        let cur = b["signature"].as_str().unwrap_or("").to_string() + d["signature"].as_str().unwrap_or("");
                        b["signature"] = Value::String(cur);
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let Some(b) = blocks.get_mut(&index) else { continue };
                if b["type"] == "tool_use" {
                    let raw = partial.remove(&index).unwrap_or_default();
                    let id = b["id"].as_str().unwrap_or("").to_string();
                    let name = b["name"].as_str().unwrap_or("").to_string();
                    let parsed = if raw.trim().is_empty() { Some(json!({})) } else { serde_json::from_str::<Value>(&raw).ok() };
                    match parsed {
                        Some(v) if v.is_object() => b["input"] = v,
                        _ => {
                            turn.bad_inputs.push(id.clone());
                            b["input"] = json!({});
                        }
                    }
                    on_event(ChatEvent::ToolStart { id, name, input: b["input"].to_string() });
                }
            }
            "message_delta" => {
                if let Some(r) = ev["delta"]["stop_reason"].as_str() {
                    turn.stop_reason = r.to_string();
                }
            }
            "message_stop" => {
                stopped = true;
                break;
            }
            "error" => {
                let msg = ev["error"]["message"].as_str().unwrap_or("unknown error");
                let kind = ev["error"]["type"].as_str().unwrap_or("error");
                return Err(StreamError::Message(format!("{kind}: {msg}")));
            }
            _ => {}
        }
    }
    if !stopped && turn.stop_reason.is_empty() {
        return Err(StreamError::Message("the response stream ended unexpectedly".into()));
    }
    turn.content = blocks.into_values().collect();
    Ok(turn)
}
