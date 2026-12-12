//! MCP server over the engine tool registry. CONTRACT (T0): signatures fixed, bodies owned by the
//! MCP thread.
//!
//! `tools/list` and `tools/call` map 1:1 onto `pm_engine::tools::{list, call}`. Pictures come back
//! as MCP image content (base64 PNG) after the text block. The registry may be empty: the server
//! then lists no tools and answers any call with an error result.
use std::borrow::Cow;
use std::sync::Arc;

use base64::Engine as _;
use pm_engine::SharedEngine;
use pm_engine::tools::{ToolOutput, ToolSpec};
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    ListToolsResult, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{MaybeSendFuture, RequestContext, RoleServer};
use serde_json::{Map, Value as Json};

/// Where tool specs and calls come from. The real one is the engine registry; tests use a fake.
trait Backend: Send + Sync + 'static {
    fn list(&self) -> Vec<ToolSpec>;
    fn call(&self, name: &str, args: &Json) -> ToolOutput;
}

struct EngineBackend(SharedEngine);

impl Backend for EngineBackend {
    fn list(&self) -> Vec<ToolSpec> {
        pm_engine::tools::list()
    }
    fn call(&self, name: &str, args: &Json) -> ToolOutput {
        // `tools::call` must not panic, but a poisoned lock or a bug must never take the server down.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pm_engine::tools::call(&self.0, name, args)
        }))
        .unwrap_or_else(|_| ToolOutput {
            text: format!("tool {name} failed internally"),
            image_png: None,
            is_error: true,
        })
    }
}

#[derive(Clone)]
struct PmServer {
    backend: Arc<dyn Backend>,
}

impl PmServer {
    fn new(backend: impl Backend) -> Self {
        Self { backend: Arc::new(backend) }
    }

    fn tools(&self) -> Vec<Tool> {
        self.backend.list().into_iter().map(to_tool).collect()
    }
}

fn to_tool(spec: ToolSpec) -> Tool {
    let schema: Map<String, Json> = match spec.input_schema {
        Json::Object(m) if !m.is_empty() => m,
        _ => {
            let mut m = Map::new();
            m.insert("type".into(), Json::String("object".into()));
            m
        }
    };
    let mut tool = Tool::new(spec.name, spec.description, Arc::new(schema));
    let mut ann = ToolAnnotations::new();
    ann.read_only_hint = Some(!spec.mutates);
    tool.annotations = Some(ann);
    tool
}

fn to_result(out: ToolOutput) -> CallToolResult {
    let mut content = vec![ContentBlock::text(out.text)];
    if let Some(png) = out.image_png {
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        content.push(ContentBlock::image(data, "image/png"));
    }
    if out.is_error { CallToolResult::error(content) } else { CallToolResult::success(content) }
}

impl ServerHandler for PmServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + MaybeSendFuture + '_ {
        let mut result = ListToolsResult::default();
        result.tools = self.tools();
        std::future::ready(Ok(result))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, ErrorData>> + MaybeSendFuture + '_ {
        let backend = self.backend.clone();
        async move {
            let name: Cow<'static, str> = request.name;
            let args = Json::Object(request.arguments.unwrap_or_default());
            // Engine calls can be slow (renders, exports) and block on a mutex: keep them off the
            // async worker threads.
            let n = name.to_string();
            let out = tokio::task::spawn_blocking(move || backend.call(&n, &args))
                .await
                .unwrap_or_else(|e| ToolOutput {
                    text: format!("tool {name} failed: {e}"),
                    image_png: None,
                    is_error: true,
                });
            Ok(CallToolResponse::Complete(to_result(out)))
        }
    }
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("pm-mcp")
        .build()?)
}

/// Serve MCP on stdin/stdout until the client disconnects (blocking). Used by `pm mcp`.
pub fn serve_stdio(engine: SharedEngine) -> anyhow::Result<()> {
    use rmcp::ServiceExt;
    let rt = runtime()?;
    rt.block_on(async move {
        let service = PmServer::new(EngineBackend(engine))
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| anyhow::anyhow!("mcp stdio start failed: {e}"))?;
        service.waiting().await.map_err(|e| anyhow::anyhow!("mcp stdio failed: {e}"))?;
        Ok(())
    })
}

pub struct HttpServer {
    pub port: u16,
    _stop: Option<Box<dyn FnOnce() + Send>>,
}

impl HttpServer {
    /// e.g. http://127.0.0.1:7878/mcp
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        if let Some(stop) = self._stop.take() {
            stop();
        }
    }
}

/// Serve streamable-HTTP MCP on 127.0.0.1 in a background thread (the app does this so outside
/// agents can drive the open document). `port` 0 picks a free one. Dropping the handle stops it.
pub fn serve_http(engine: SharedEngine, port: u16) -> anyhow::Result<HttpServer> {
    serve_http_with(PmServer::new(EngineBackend(engine)), port)
}

fn serve_http_with(server: PmServer, port: u16) -> anyhow::Result<HttpServer> {
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
    use tokio_util::sync::CancellationToken;

    let rt = runtime()?;
    // Bind synchronously so errors (port in use) reach the caller.
    let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
    std_listener.set_nonblocking(true)?;
    let port = std_listener.local_addr()?.port();

    let ct = CancellationToken::new();
    let config = StreamableHttpServerConfig::default().with_cancellation_token(ct.child_token());
    let service: StreamableHttpService<PmServer, LocalSessionManager> =
        StreamableHttpService::new(move || Ok(server.clone()), Default::default(), config);
    let router = axum::Router::new().route_service("/mcp", service);

    let ct2 = ct.clone();
    rt.spawn(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(std_listener) else { return };
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move { ct2.cancelled_owned().await })
            .await;
    });

    // The runtime lives on a thread of its own so dropping it never blocks (or panics) inside an
    // async context; the stop closure cancels the server and lets that thread tear it down.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::Builder::new().name("pm-mcp-http".into()).spawn(move || {
        let _ = rx.recv();
        rt.shutdown_timeout(std::time::Duration::from_secs(2));
    })?;
    let stop = Box::new(move || {
        ct.cancel();
        let _ = tx.send(());
    });
    Ok(HttpServer { port, _stop: Some(stop) })
}

#[cfg(test)]
mod tests;
