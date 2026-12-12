use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

fn ev(v: Value) -> String {
    format!("event: {}\ndata: {}\n\n", v["type"].as_str().unwrap(), v)
}

fn text_stream(parts: &[&str]) -> String {
    let mut s = ev(json!({"type":"message_start","message":{"id":"msg_1","role":"assistant","content":[]}}));
    s += &ev(json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}));
    for p in parts {
        s += &ev(json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":p}}));
    }
    s += &ev(json!({"type":"content_block_stop","index":0}));
    s += &ev(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}));
    s + &ev(json!({"type":"message_stop"}))
}

/// thinking block + text + one tool call whose JSON arrives in pieces.
fn tool_stream(input_parts: &[&str]) -> String {
    let mut s = ev(json!({"type":"message_start","message":{"id":"msg_2","role":"assistant","content":[]}}));
    s += &ev(json!({"type":"ping"}));
    s += &ev(json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}));
    s += &ev(json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"SIG"}}));
    s += &ev(json!({"type":"content_block_stop","index":0}));
    s += &ev(json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}));
    s += &ev(json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Looking."}}));
    s += &ev(json!({"type":"content_block_stop","index":1}));
    s += &ev(json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"edit_source","input":{}}}));
    for p in input_parts {
        s += &ev(json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":p}}));
    }
    s += &ev(json!({"type":"content_block_stop","index":2}));
    s += &ev(json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}));
    s + &ev(json!({"type":"message_stop"}))
}

type Requests = Arc<Mutex<Vec<Value>>>;

fn session(responses: Vec<Result<String, String>>) -> (ChatSession, Requests) {
    let requests: Requests = Arc::default();
    let t = ScriptedTransport { responses: VecDeque::from(responses), requests: requests.clone() };
    let cfg = AiConfig { api_key: Some("k".into()), model: DEFAULT_MODEL.into(), base_url: DEFAULT_BASE_URL.into() };
    (ChatSession::with_transport(cfg, Box::new(t)), requests)
}

fn run(s: &mut ChatSession, msg: &str, cancel: &AtomicBool) -> Vec<ChatEvent> {
    let engine = pm_engine::Engine::new().shared();
    let mut events = vec![];
    s.send(msg, &engine, cancel, &mut |e| events.push(e));
    events
}

#[test]
fn streams_text_and_keeps_history() {
    let (mut s, reqs) = session(vec![Ok(text_stream(&["Hel", "lo"])), Ok(text_stream(&["again"]))]);
    let ev = run(&mut s, "hi", &AtomicBool::new(false));
    let text: String = ev.iter().filter_map(|e| if let ChatEvent::Text(t) = e { Some(t.as_str()) } else { None }).collect();
    assert_eq!(text, "Hello");
    assert!(matches!(ev.last(), Some(ChatEvent::Done)));
    run(&mut s, "more", &AtomicBool::new(false));
    let r = reqs.lock().unwrap();
    // second request replays user, assistant, user
    assert_eq!(r[1]["messages"].as_array().unwrap().len(), 3);
    assert_eq!(r[1]["messages"][1]["content"][0]["text"], "Hello");
}

#[test]
fn request_has_caching_streaming_and_system() {
    let (mut s, reqs) = session(vec![Ok(text_stream(&["x"]))]);
    run(&mut s, "hi", &AtomicBool::new(false));
    let r = &reqs.lock().unwrap()[0];
    assert_eq!(r["stream"], true);
    assert_eq!(r["model"], DEFAULT_MODEL);
    assert_eq!(r["system"][0]["cache_control"]["type"], "ephemeral");
    let sys = r["system"][0]["text"].as_str().unwrap();
    assert!(sys.contains("get_source") && sys.contains(pm_lang::REFERENCE.lines().next().unwrap()));
    assert_eq!(r["fallbacks"], "default");
}

#[test]
fn tool_loop_runs_tool_and_replays_blocks() {
    let (mut s, reqs) = session(vec![Ok(tool_stream(&["{\"old\":\"a\",", "\"new\":\"b\"}"])), Ok(text_stream(&["done"]))]);
    let ev = run(&mut s, "edit", &AtomicBool::new(false));
    let start = ev.iter().find_map(|e| if let ChatEvent::ToolStart { id, name, input } = e { Some((id.clone(), name.clone(), input.clone())) } else { None }).unwrap();
    assert_eq!(start.0, "toolu_1");
    assert_eq!(start.1, "edit_source");
    assert_eq!(serde_json::from_str::<Value>(&start.2).unwrap(), json!({"old":"a","new":"b"}));
    assert!(ev.iter().any(|e| matches!(e, ChatEvent::ToolEnd { id, .. } if id == "toolu_1")));
    assert!(matches!(ev.last(), Some(ChatEvent::Done)));
    let r = reqs.lock().unwrap();
    let msgs = r[1]["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    // thinking block replayed unchanged (with signature), then text, then tool_use with parsed input
    let a = &msgs[1]["content"];
    assert_eq!(a[0]["type"], "thinking");
    assert_eq!(a[0]["signature"], "SIG");
    assert_eq!(a[2]["input"]["new"], "b");
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "toolu_1");
}

#[test]
fn truncated_tool_input_returns_error_result() {
    let (mut s, reqs) = session(vec![Ok(tool_stream(&["{\"old\":\"a"])), Ok(text_stream(&["ok"]))]);
    run(&mut s, "edit", &AtomicBool::new(false));
    let r = reqs.lock().unwrap();
    let res = &r[1]["messages"][2]["content"][0];
    assert_eq!(res["is_error"], true);
    assert!(res["content"].as_str().unwrap().contains("not valid JSON"));
}

#[test]
fn http_error_rolls_back_history() {
    let (mut s, reqs) = session(vec![Err("API error (HTTP 500): boom".into()), Ok(text_stream(&["fine"]))]);
    let ev = run(&mut s, "hi", &AtomicBool::new(false));
    assert!(ev.iter().any(|e| matches!(e, ChatEvent::Error(m) if m.contains("boom"))));
    assert!(matches!(ev.last(), Some(ChatEvent::Done)));
    run(&mut s, "retry", &AtomicBool::new(false));
    assert_eq!(reqs.lock().unwrap()[1]["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn cancel_stops_and_rolls_back() {
    let (mut s, reqs) = session(vec![Ok(text_stream(&["a"])), Ok(text_stream(&["b"]))]);
    let cancel = AtomicBool::new(true);
    let ev = run(&mut s, "hi", &cancel);
    assert!(matches!(ev.as_slice(), [ChatEvent::Done]));
    run(&mut s, "again", &AtomicBool::new(false));
    assert_eq!(reqs.lock().unwrap().last().unwrap()["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn stream_error_event_surfaces() {
    let sse = ev(json!({"type":"message_start","message":{}})) + &ev(json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}));
    let (mut s, _) = session(vec![Ok(sse)]);
    let ev = run(&mut s, "hi", &AtomicBool::new(false));
    assert!(ev.iter().any(|e| matches!(e, ChatEvent::Error(m) if m.contains("Overloaded"))));
}

#[test]
fn missing_key_hint() {
    let mut s = ChatSession::new(AiConfig { api_key: None, model: DEFAULT_MODEL.into(), base_url: DEFAULT_BASE_URL.into() });
    let ev = run(&mut s, "hi", &AtomicBool::new(false));
    assert!(matches!(&ev[0], ChatEvent::Error(m) if m.contains("ANTHROPIC_API_KEY")));
}

#[test]
fn config_env_then_file() {
    let file = "api_key = \"filekey\"\nmodel = \"claude-sonnet-5-5\"\nbase_url = \"http://localhost:1\"\n";
    let none = |_: &str| None;
    let c = AiConfig::from_sources(&none, Some(file));
    assert_eq!((c.api_key.as_deref(), c.model.as_str(), c.base_url.as_str()), (Some("filekey"), "claude-sonnet-5-5", "http://localhost:1"));
    let env = |k: &str| (k == "ANTHROPIC_API_KEY").then(|| "envkey".to_string());
    assert_eq!(AiConfig::from_sources(&env, Some(file)).api_key.as_deref(), Some("envkey"));
    let d = AiConfig::from_sources(&none, None);
    assert_eq!((d.api_key, d.model.as_str(), d.base_url.as_str()), (None, DEFAULT_MODEL, DEFAULT_BASE_URL));
}

#[test]
fn image_tool_result_is_base64_block() {
    let out = ToolOutput { text: "iso".into(), image_png: Some(vec![1, 2, 3]), is_error: false };
    let b = tool_result_block("t", &out);
    assert_eq!(b["content"][1]["type"], "image");
    assert_eq!(b["content"][1]["source"]["data"], "AQID");
    assert!(summarize(&out).contains("+image"));
}
