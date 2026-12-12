use super::*;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::json;

struct Fake;
impl Backend for Fake {
    fn list(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "echo",
                description: "Echo the msg argument",
                input_schema: json!({"type":"object","properties":{"msg":{"type":"string"}}}),
                mutates: false,
            },
            ToolSpec { name: "pic", description: "Return a picture", input_schema: json!({}), mutates: false },
        ]
    }
    fn call(&self, name: &str, args: &Json) -> ToolOutput {
        match name {
            "echo" => ToolOutput { text: args["msg"].as_str().unwrap_or("").into(), ..Default::default() },
            "pic" => ToolOutput { text: "png".into(), image_png: Some(vec![137, 80, 78, 71]), is_error: false },
            _ => ToolOutput { text: format!("unknown tool {name}"), image_png: None, is_error: true },
        }
    }
}

async fn session<B: Backend>(b: B) -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
    let (c, s) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        if let Ok(svc) = PmServer::new(b).serve(s).await {
            let _ = svc.waiting().await;
        }
    });
    ().serve(c).await.expect("client init")
}

fn args(v: Json) -> Option<Map<String, Json>> {
    v.as_object().cloned()
}

#[tokio::test]
async fn list_and_call_map_onto_backend() {
    let client = session(Fake).await;
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "echo");
    assert_eq!(tools[0].input_schema["properties"]["msg"]["type"], "string");
    // An empty schema is still a valid object schema.
    assert_eq!(tools[1].input_schema["type"], "object");

    let mut p = CallToolRequestParams::new("echo");
    p.arguments = args(json!({"msg": "hi"}));
    let r = client.call_tool(p).await.unwrap();
    assert_ne!(r.is_error, Some(true));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["content"][0]["text"], "hi");

    let v = serde_json::to_value(client.call_tool(CallToolRequestParams::new("pic")).await.unwrap()).unwrap();
    assert_eq!(v["content"][1]["type"], "image");
    assert_eq!(v["content"][1]["mimeType"], "image/png");
    assert_eq!(v["content"][1]["data"], "iVBORw==");
}

#[tokio::test]
async fn errors_are_tool_results() {
    let client = session(Fake).await;
    let r = client.call_tool(CallToolRequestParams::new("nope")).await.unwrap();
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["isError"], true);
    assert!(v["content"][0]["text"].as_str().unwrap().contains("unknown tool"));
}

#[tokio::test]
async fn real_registry_even_if_empty() {
    let engine = pm_engine::Engine::new().shared();
    let client = session(EngineBackend(engine)).await;
    let tools = client.list_all_tools().await.unwrap();
    // Every registered tool has an object schema; an empty registry is fine.
    for t in &tools {
        assert_eq!(t.input_schema["type"], "object");
    }
    let r = client.call_tool(CallToolRequestParams::new("definitely_not_a_tool")).await.unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap()["isError"], true);
}

#[test]
fn http_binds_and_stops() {
    let srv = serve_http_with(PmServer::new(Fake), 0).unwrap();
    assert!(srv.port != 0);
    let addr = format!("127.0.0.1:{}", srv.port);
    assert!(std::net::TcpStream::connect(&addr).is_ok());
    // A second server on the same port fails cleanly.
    assert!(serve_http_with(PmServer::new(Fake), srv.port).is_err());
    drop(srv);
}

#[test]
fn http_answers_initialize() {
    use std::io::{Read, Write};
    let srv = serve_http_with(PmServer::new(Fake), 0).unwrap();
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        srv.port, body.len(), body
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    assert!(buf.starts_with("HTTP/1.1 200"), "{buf}");
    assert!(buf.contains("protocolVersion"), "{buf}");
}
