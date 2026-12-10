//! Motor de protocolo sobre o SDK oficial `rmcp` (3.13) atrás da costura do `kit-mcp`.
//!
//! Mantém o contrato do produto (ADR-012 R9):
//! - `tools/list` preserva os schemas estáticos sem injetar `$schema` e preenche `readOnlyHint`;
//! - `tools/call` em tool desconhecida devolve texto `"Unknown tool: {name}"` com `isError: false`;
//! - modo `read_only` recusa tools `mutating` com `isError: true`;
//! - `serverInfo` explícito a partir de `ServerInfo`.

use std::sync::Arc;

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, ContentBlock,
        Implementation, InitializeRequestParams, ListToolsResult, PaginatedRequestParams,
        ProtocolVersion, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
    },
    service::{QuitReason, RequestContext, ServerInitializeError, serve_directly, serve_server},
    transport::{IntoTransport, stdio},
};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Server, ServerInfo, ToolHandler, ToolSpec, rpc_error};

#[derive(Debug)]
struct Adapter<H> {
    info: ServerInfo,
    tools: &'static [ToolSpec],
    read_only: bool,
    handler: Arc<H>,
}

impl<H> Clone for Adapter<H> {
    fn clone(&self) -> Self {
        Self {
            info: self.info,
            tools: self.tools,
            read_only: self.read_only,
            handler: Arc::clone(&self.handler),
        }
    }
}

impl<H: ToolHandler + Send + Sync + 'static> ServerHandler for Adapter<H> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(self.info.name, self.info.version))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools = self
            .tools
            .iter()
            .map(|t| {
                let schema = serde_json::from_str::<serde_json::Map<String, Value>>(t.input_schema)
                    .unwrap_or_else(|_| {
                        let mut fallback = serde_json::Map::new();
                        fallback.insert("type".to_owned(), Value::String("object".to_owned()));
                        fallback
                    });
                Tool::new(t.name, t.description, Arc::new(schema))
                    .annotate(ToolAnnotations::new().read_only(!t.mutating))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.as_ref();
        let Some(spec) = self.tools.iter().find(|t| t.name == name) else {
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "Unknown tool: {name}"
            ))])
            .into());
        };
        if self.read_only && spec.mutating {
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "Read-only mode: '{name}' is disabled."
            ))])
            .into());
        }
        let args = Value::Object(request.arguments.unwrap_or_default());
        let result = match self.handler.call(name, args).await {
            Ok(output) => CallToolResult::success(vec![ContentBlock::text(output.into_string())]),
            Err(err) => CallToolResult::error(vec![ContentBlock::text(err.to_string())]),
        };
        Ok(result.into())
    }
}

impl<H: ToolHandler + Send + Sync + 'static> Server<H> {
    fn adapter(&self) -> Adapter<H> {
        Adapter {
            info: self.info,
            tools: self.tools,
            read_only: self.read_only,
            handler: Arc::clone(&self.handler),
        }
    }

    pub(crate) async fn handle_impl(&self, message: Value) -> Option<Value> {
        let Some(object) = message.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        };
        let id = object.get("id")?;
        let method = object
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if method.is_empty() {
            return Some(rpc_error(id.clone(), -32600, "Invalid Request"));
        }

        // Chamadas unitárias em processo (`server.handle(...)` sem `_meta`) para métodos de sessão
        // pós-handshake usam `serve_directly`, mantendo compatíveis os testes dos servidores MCP.
        let has_meta = object.get("params").and_then(|p| p.get("_meta")).is_some();
        let direct_session = !has_meta && matches!(method, "tools/list" | "tools/call" | "ping");

        let mut line = message.to_string();
        line.push('\n');
        let (mut in_tx, in_rx) = tokio::io::duplex(64 * 1024);
        let (out_tx, mut out_rx) = tokio::io::duplex(64 * 1024);
        let adapter = self.adapter();

        let feed = async move {
            in_tx.write_all(line.as_bytes()).await?;
            in_tx.shutdown().await?;
            drop(in_tx);
            Ok::<_, std::io::Error>(())
        };

        let run = async move {
            if direct_session {
                let peer = InitializeRequestParams::new(
                    ClientCapabilities::default(),
                    Implementation::new("kit-mcp-handle", "0"),
                )
                .with_protocol_version(ProtocolVersion::V_2025_11_25);
                let running = serve_directly(adapter, (in_rx, out_tx), Some(peer));
                wait_running(running).await
            } else {
                serve_transport(adapter, (in_rx, out_tx)).await
            }
        };

        let mut raw_out = Vec::new();
        let drain = out_rx.read_to_end(&mut raw_out);
        let (feed_res, run_res, drain_res) = tokio::join!(feed, run, drain);
        if feed_res.is_err() || run_res.is_err() || drain_res.is_err() {
            return None;
        }
        let text = String::from_utf8(raw_out).ok()?;
        let first_line = text.lines().find(|l| !l.trim().is_empty())?;
        serde_json::from_str(first_line).ok()
    }

    pub(crate) async fn serve_impl<R, W>(&self, mut reader: R, mut writer: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let adapter = self.adapter();
        let (mut in_tx, in_rx) = tokio::io::duplex(64 * 1024);
        let (out_tx, mut out_rx) = tokio::io::duplex(64 * 1024);

        let drive_server = async move {
            let pump_in = async move {
                let _ = tokio::io::copy(&mut reader, &mut in_tx).await;
                let _ = in_tx.shutdown().await;
                drop(in_tx);
            };
            tokio::select! {
                res = serve_transport(adapter, (in_rx, out_tx)) => res,
                () = async {
                    pump_in.await;
                    std::future::pending::<()>().await;
                } => unreachable!(),
            }
        };
        let pump_out = async move {
            tokio::io::copy(&mut out_rx, &mut writer).await?;
            writer.flush().await
        };

        let (server_res, out_res) = tokio::join!(drive_server, pump_out);
        server_res?;
        out_res
    }

    pub(crate) async fn serve_stdio_impl(&self) -> std::io::Result<()> {
        serve_transport(self.adapter(), stdio()).await
    }
}

async fn serve_transport<H, T, E, A>(adapter: Adapter<H>, transport: T) -> std::io::Result<()>
where
    H: ToolHandler + Send + Sync + 'static,
    T: IntoTransport<RoleServer, E, A>,
    E: std::error::Error + Send + Sync + 'static,
{
    match serve_server(adapter, transport).await {
        Ok(running) => wait_running(running).await,
        // EOF limpo antes de `initialize` (ex.: após `server/discover` ou stdin vazio) é saída normal.
        Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
        Err(err) => Err(std::io::Error::other(err.to_string())),
    }
}

async fn wait_running<H: ToolHandler + Send + Sync + 'static>(
    running: rmcp::service::RunningService<RoleServer, Adapter<H>>,
) -> std::io::Result<()> {
    match running.waiting().await {
        Ok(QuitReason::Closed | QuitReason::Cancelled) => Ok(()),
        Ok(QuitReason::JoinError(err)) => Err(std::io::Error::other(err)),
        Ok(other) => Err(std::io::Error::other(format!(
            "unexpected server exit: {other:?}"
        ))),
        Err(err) => Err(std::io::Error::other(err)),
    }
}
