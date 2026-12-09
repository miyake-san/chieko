//! Servidor MCP sobre **stdio**, independente de SDK.
//!
//! Por que não `rmcp` agora? O spike 0.5 do plano ainda não foi feito. Este crate implementa o
//! fallback já previsto no risco R1 (JSON-RPC mínimo: `initialize`, `ping`, `tools/list`,
//! `tools/call`) atrás de uma API que **não vaza** o SDK: trocar por `rmcp` depois significa
//! reescrever só [`Server::serve`], não os servidores.
//!
//! Garantias:
//!
//! - **stdout limpo**: só frames JSON-RPC (uma linha por mensagem). Logs vão para stderr
//!   ([`init_stderr_tracing`]).
//! - **orçamento de tools** ([`assert_tool_budget`], ADR-001) e **modo somente-leitura**
//!   (tools `mutating` recusadas).
//! - tool desconhecida → texto `Unknown tool: {name}` **sem** `isError`, por paridade com o
//!   servidor Python (D-mcp-2).
//!
//! # Duas eras do protocolo (servidor *dual-era*)
//!
//! Verificado na spec (modelcontextprotocol.io, 2026-12-09): a revisão atual é `2026-07-28` e **não
//! tem handshake**; as anteriores (`2025-11-25` e antes) usam `initialize`.
//!
//! - **Legacy** ([`SUPPORTED_PROTOCOLS`]): `initialize` negocia a versão; `tools/list` e
//!   `tools/call` funcionam sem `_meta`. É o comportamento original, inalterado.
//! - **Modern** ([`MODERN_PROTOCOLS`]): a requisição declara a versão em
//!   `params._meta["io.modelcontextprotocol/protocolVersion"]` e o servidor a aceita ou rejeita
//!   sozinha. Versão desconhecida → erro `-32022` com `data.supported`/`data.requested`;
//!   `_meta.io.modelcontextprotocol/clientCapabilities` ausente → `-32602`; resultados levam
//!   `resultType: "complete"`. `server/discover` (**MUST** na spec) devolve versões, capabilities e
//!   `serverInfo` em `_meta`.
//!
//! A era de cada requisição é decidida por ela mesma (sem estado de sessão). Chaves `_meta`
//! desconhecidas são ignoradas. 🔶 Não testado contra clientes reais (Claude Desktop, Copilot…).

use std::future::Future;

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// Revisões *legacy* (com `initialize`) que este servidor fala (mais nova por último).
pub const SUPPORTED_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// Revisões *modern* (versão por requisição, sem `initialize`). É o que `server/discover` anuncia
/// e o que o erro `-32022` lista em `data.supported`.
pub const MODERN_PROTOCOLS: &[&str] = &["2026-07-28"];

const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// Código do `UnsupportedProtocolVersionError` (spec `2026-07-28`, página de versionamento).
pub const UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;

/// Era de protocolo de uma requisição.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Era {
    Legacy,
    Modern,
}

impl Era {
    /// Na era moderna todo resultado leva `resultType: "complete"`.
    fn stamp(self, mut result: Value) -> Value {
        if self == Self::Modern
            && let Some(object) = result.as_object_mut()
        {
            object.insert("resultType".to_owned(), json!("complete"));
        }
        result
    }
}

/// Descrição estática de uma tool. Declarar as tools como `const` permite testar orçamento e
/// snapshot de `tools/list` sem subir o servidor.
#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    /// Nome da tool (contrato com clientes: não renomear).
    pub name: &'static str,
    /// Descrição para o modelo.
    pub description: &'static str,
    /// JSON Schema da entrada, como texto JSON (validado por [`validate_tools`]).
    pub input_schema: &'static str,
    /// `true` se altera estado (escrita/remoção). Bloqueada em modo somente-leitura.
    pub mutating: bool,
}

/// Falha de uma tool — vira `isError: true` na resposta.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    /// Argumentos ausentes ou com tipo errado.
    #[error("invalid arguments: {0}")]
    InvalidArguments(String),
    /// A operação falhou.
    #[error("{0}")]
    Failed(String),
}

impl ToolError {
    /// Atalho para [`ToolError::Failed`] a partir de qualquer erro exibível.
    #[must_use]
    pub fn failed(err: impl std::fmt::Display) -> Self {
        Self::Failed(err.to_string())
    }
}

/// Saída de sucesso de uma tool: um único bloco de texto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput(String);

impl ToolOutput {
    /// Texto literal.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// JSON compacto (os clientes fazem parse; o Python emitia `ensure_ascii`, o que não importa
    /// para quem parseia — compare JSON parseado nos testes de paridade).
    ///
    /// # Errors
    ///
    /// [`ToolError::Failed`] se `value` não serializa.
    pub fn json<T: Serialize>(value: &T) -> Result<Self, ToolError> {
        serde_json::to_string(value)
            .map(Self)
            .map_err(ToolError::failed)
    }

    /// O texto da saída.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Desserializa os argumentos de uma tool.
///
/// # Errors
///
/// [`ToolError::InvalidArguments`] com a mensagem do `serde`.
pub fn parse_args<T: DeserializeOwned>(args: Value) -> Result<T, ToolError> {
    serde_json::from_value(args).map_err(|e| ToolError::InvalidArguments(e.to_string()))
}

/// Roda trabalho **síncrono** (SQLite, `std::fs`) fora das threads do runtime.
///
/// # Errors
///
/// O erro de `f`, ou [`ToolError::Failed`] se a tarefa entrar em pânico.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(ToolError::failed)?
}

/// Implementação das tools de um servidor. Genérica (sem `dyn`): o servidor é monomorfizado.
pub trait ToolHandler {
    /// Executa a tool `name` (já verificada contra a tabela estática e o modo somente-leitura).
    fn call(
        &self,
        name: &str,
        args: Value,
    ) -> impl Future<Output = Result<ToolOutput, ToolError>> + Send;
}

/// Identidade do servidor, devolvida em `initialize`.
#[derive(Debug, Clone, Copy)]
pub struct ServerInfo {
    /// Nome do servidor (ex.: `chieko-knowledge-server`).
    pub name: &'static str,
    /// Versão.
    pub version: &'static str,
}

/// Servidor MCP: tabela estática de tools + handler.
#[derive(Debug)]
pub struct Server<H> {
    info: ServerInfo,
    tools: &'static [ToolSpec],
    read_only: bool,
    handler: H,
}

impl<H: ToolHandler + Sync> Server<H> {
    /// Cria o servidor. Verifique o orçamento/schemas nos testes do crate do servidor com
    /// [`assert_tool_budget`] e [`validate_tools`].
    #[must_use]
    pub fn new(info: ServerInfo, tools: &'static [ToolSpec], handler: H) -> Self {
        Self {
            info,
            tools,
            read_only: false,
            handler,
        }
    }

    /// Ativa/desativa o modo somente-leitura (tools `mutating` passam a ser recusadas).
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Processa uma mensagem JSON-RPC. `None` para notificações (sem resposta).
    pub async fn handle(&self, message: Value) -> Option<Value> {
        let Some(object) = message.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        };
        let id = object.get("id").cloned();
        let method = object
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = object.get("params").cloned().unwrap_or(Value::Null);

        let Some(id) = id else {
            // Notificação (ex.: notifications/initialized): nunca responde.
            return None;
        };
        let era = match era_of(&id, method, &params) {
            Ok(era) => era,
            Err(rejection) => return Some(*rejection),
        };
        Some(match method {
            "initialize" => rpc_result(id, self.initialize(&params)),
            "server/discover" => rpc_result(id, self.discover()),
            "ping" => rpc_result(id, json!({})),
            "tools/list" => rpc_result(id, era.stamp(self.list_tools())),
            "tools/call" => match self.call_tool(&params).await {
                Ok(result) => rpc_result(id, era.stamp(result)),
                Err(message) => rpc_error(id, -32602, &message),
            },
            "" => rpc_error(id, -32600, "Invalid Request"),
            other => rpc_error(id, -32601, &format!("Method not found: {other}")),
        })
    }

    /// `DiscoverResult` (spec `2026-07-28`, `server/discover`). `ttlMs`/`cacheScope` e
    /// `instructions` são opcionais/indefinidos na página lida e por isso não são enviados.
    fn discover(&self) -> Value {
        json!({
            "resultType": "complete",
            "supportedVersions": MODERN_PROTOCOLS,
            "capabilities": { "tools": {} },
            "_meta": {
                META_SERVER_INFO: { "name": self.info.name, "version": self.info.version },
            },
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = requested
            .filter(|v| SUPPORTED_PROTOCOLS.contains(v))
            .unwrap_or(SUPPORTED_PROTOCOLS[SUPPORTED_PROTOCOLS.len() - 1]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": self.info.name, "version": self.info.version },
        })
    }

    fn list_tools(&self) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "inputSchema": serde_json::from_str::<Value>(t.input_schema)
                        .unwrap_or_else(|_| json!({"type": "object"})),
                    "annotations": { "readOnlyHint": !t.mutating },
                })
            })
            .collect();
        json!({ "tools": tools })
    }

    async fn call_tool(&self, params: &Value) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing tool name".to_owned())?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let Some(spec) = self.tools.iter().find(|t| t.name == name) else {
            return Ok(tool_result(&format!("Unknown tool: {name}"), false));
        };
        if self.read_only && spec.mutating {
            return Ok(tool_result(
                &format!("Read-only mode: '{name}' is disabled."),
                true,
            ));
        }
        Ok(match self.handler.call(name, args).await {
            Ok(output) => tool_result(output.as_str(), false),
            Err(err) => tool_result(&err.to_string(), true),
        })
    }

    /// Laço de serviço sobre qualquer leitor/escritor: uma mensagem JSON por linha.
    ///
    /// # Errors
    ///
    /// Erros de I/O na leitura/escrita.
    pub async fn serve<R, W>(&self, reader: R, mut writer: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = reader.lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.handle(message).await,
                Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
            };
            if let Some(reply) = reply {
                let mut frame = reply.to_string();
                frame.push('\n');
                writer.write_all(frame.as_bytes()).await?;
                writer.flush().await?;
            }
        }
        Ok(())
    }

    /// [`Server::serve`] sobre o stdin/stdout do processo.
    ///
    /// # Errors
    ///
    /// Erros de I/O.
    pub async fn serve_stdio(&self) -> std::io::Result<()> {
        self.serve(BufReader::new(tokio::io::stdin()), tokio::io::stdout())
            .await
    }
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Decide a era da requisição. `Err` já é a resposta de rejeição (boxed: é grande).
///
/// - `initialize` é sempre *legacy*.
/// - Sem `_meta[protocolVersion]` → *legacy* (comportamento original, sem exigir nada).
/// - Com a chave: versão não-string → `-32602`; fora de [`MODERN_PROTOCOLS`] → `-32022`; e, exceto
///   em `server/discover`, `clientCapabilities` ausente → `-32602` (campo obrigatório na spec).
fn era_of(id: &Value, method: &str, params: &Value) -> Result<Era, Box<Value>> {
    if method == "initialize" {
        return Ok(Era::Legacy);
    }
    let Some(meta) = params.get("_meta").and_then(Value::as_object) else {
        return Ok(Era::Legacy);
    };
    let Some(version) = meta.get(META_PROTOCOL_VERSION) else {
        return Ok(Era::Legacy);
    };
    let Some(version) = version.as_str() else {
        return Err(Box::new(rpc_error(
            id.clone(),
            -32602,
            &format!("_meta.{META_PROTOCOL_VERSION} must be a string"),
        )));
    };
    if !MODERN_PROTOCOLS.contains(&version) {
        return Err(Box::new(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": UNSUPPORTED_PROTOCOL_VERSION,
                "message": "Unsupported protocol version",
                "data": { "supported": MODERN_PROTOCOLS, "requested": version },
            },
        })));
    }
    if method != "server/discover" && !meta.contains_key(META_CLIENT_CAPABILITIES) {
        return Err(Box::new(rpc_error(
            id.clone(),
            -32602,
            &format!("missing required _meta field: {META_CLIENT_CAPABILITIES}"),
        )));
    }
    Ok(Era::Modern)
}

fn tool_result(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

/// Falha na verificação das tabelas de tools.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolTableError {
    /// Mais tools que o orçamento (ADR-001).
    #[error("{count} tools excedem o orçamento de {max}")]
    OverBudget {
        /// Quantidade declarada.
        count: usize,
        /// Máximo permitido.
        max: usize,
    },
    /// Nome repetido.
    #[error("tool duplicada: {0}")]
    Duplicate(&'static str),
    /// `input_schema` inválido (não é JSON de objeto).
    #[error("input_schema inválido em '{0}'")]
    BadSchema(&'static str),
}

/// Orçamento de tools por servidor (ADR-001 fixa 20).
///
/// # Errors
///
/// [`ToolTableError::OverBudget`].
pub fn assert_tool_budget(tools: &[ToolSpec], max: usize) -> Result<(), ToolTableError> {
    if tools.len() > max {
        return Err(ToolTableError::OverBudget {
            count: tools.len(),
            max,
        });
    }
    Ok(())
}

/// Confere nomes únicos e schemas que são objetos JSON. Chame num `#[test]` de cada servidor.
///
/// # Errors
///
/// [`ToolTableError::Duplicate`] ou [`ToolTableError::BadSchema`].
pub fn validate_tools(tools: &[ToolSpec]) -> Result<(), ToolTableError> {
    for (i, tool) in tools.iter().enumerate() {
        if tools[..i].iter().any(|t| t.name == tool.name) {
            return Err(ToolTableError::Duplicate(tool.name));
        }
        match serde_json::from_str::<Value>(tool.input_schema) {
            Ok(Value::Object(_)) => {}
            _ => return Err(ToolTableError::BadSchema(tool.name)),
        }
    }
    Ok(())
}

/// Ponto de entrada padrão de um binário de servidor: liga o `tracing` em stderr, constrói o
/// servidor, atende stdio e converte falhas em mensagem no stderr + código de saída 1.
///
/// ```no_run
/// # use kit_mcp::{Server, ToolHandler};
/// # async fn demo<H: ToolHandler + Sync>(build: impl FnOnce() -> Result<Server<H>, String>) {
/// let _code = kit_mcp::run_stdio_server(build).await;
/// # }
/// ```
pub async fn run_stdio_server<H, E>(
    build: impl FnOnce() -> Result<Server<H>, E>,
) -> std::process::ExitCode
where
    H: ToolHandler + Sync,
    E: std::fmt::Display,
{
    init_stderr_tracing();
    let server = match build() {
        Ok(server) => server,
        Err(err) => {
            tracing::error!("não foi possível iniciar o servidor: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match server.serve_stdio().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("falha de I/O no stdio: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Inicializa `tracing` escrevendo **somente em stderr** (stdout pertence ao protocolo).
/// Nível via `RUST_LOG` (padrão `info`). Idempotente.
pub fn init_stderr_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOLS: &[ToolSpec] = &[
        ToolSpec {
            name: "echo",
            description: "Devolve o texto",
            input_schema: r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"#,
            mutating: false,
        },
        ToolSpec {
            name: "wipe",
            description: "Apaga tudo",
            input_schema: r#"{"type":"object"}"#,
            mutating: true,
        },
    ];

    struct Handler;

    impl ToolHandler for Handler {
        async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
            #[derive(serde::Deserialize)]
            struct Echo {
                text: String,
            }
            match name {
                "echo" => Ok(ToolOutput::text(parse_args::<Echo>(args)?.text)),
                "wipe" => Ok(ToolOutput::text("apagado")),
                _ => Err(ToolError::failed("sem handler")),
            }
        }
    }

    fn server() -> Server<Handler> {
        Server::new(
            ServerInfo {
                name: "t",
                version: "0.0.1",
            },
            TOOLS,
            Handler,
        )
    }

    async fn rpc(s: &Server<Handler>, msg: Value) -> Value {
        s.handle(msg).await.expect("resposta esperada")
    }

    #[tokio::test]
    async fn initialize_negotiates_protocol_version() {
        let s = server();
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).await;
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "t");
        // versão desconhecida → a mais nova que sabemos
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01"}})).await;
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
        // legacy não carrega resultType
        assert!(r["result"].get("resultType").is_none());
    }

    const PV: &str = "io.modelcontextprotocol/protocolVersion";
    const CC: &str = "io.modelcontextprotocol/clientCapabilities";

    fn modern(method: &str, extra: Value) -> Value {
        let mut params = json!({ "_meta": { PV: "2026-07-28", CC: {} } });
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
    }

    #[tokio::test]
    async fn discover_announces_modern_versions_and_server_info() {
        let s = server();
        let msg = json!({"jsonrpc":"2.0","id":3,"method":"server/discover",
            "params":{"_meta":{PV:"2026-07-28"}}});
        let r = rpc(&s, msg).await;
        assert_eq!(r["id"], 3);
        assert_eq!(r["result"]["resultType"], "complete");
        assert_eq!(r["result"]["supportedVersions"], json!(["2026-07-28"]));
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert_eq!(
            r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "t"
        );
    }

    #[tokio::test]
    async fn discover_works_without_meta() {
        let r = rpc(
            &server(),
            json!({"jsonrpc":"2.0","id":1,"method":"server/discover"}),
        )
        .await;
        assert_eq!(r["result"]["supportedVersions"], json!(["2026-07-28"]));
    }

    #[tokio::test]
    async fn discover_with_unsupported_version_returns_32022() {
        let msg = json!({"jsonrpc":"2.0","id":4,"method":"server/discover",
            "params":{"_meta":{PV:"2099-01-01"}}});
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(r["error"]["data"]["supported"], json!(["2026-07-28"]));
        assert_eq!(r["error"]["data"]["requested"], "2099-01-01");
    }

    #[tokio::test]
    async fn modern_tools_list_and_call_carry_result_type() {
        let s = server();
        let r = rpc(&s, modern("tools/list", json!({}))).await;
        assert_eq!(r["result"]["resultType"], "complete");
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 2);
        let r = rpc(
            &s,
            modern(
                "tools/call",
                json!({"name":"echo","arguments":{"text":"oi"}}),
            ),
        )
        .await;
        assert_eq!(r["result"]["resultType"], "complete");
        assert_eq!(r["result"]["content"][0]["text"], "oi");
    }

    #[tokio::test]
    async fn modern_request_without_client_capabilities_is_invalid_params() {
        let msg = json!({"jsonrpc":"2.0","id":5,"method":"tools/list",
            "params":{"_meta":{PV:"2026-07-28"}}});
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn modern_request_with_unknown_version_returns_32022() {
        let msg = json!({"jsonrpc":"2.0","id":6,"method":"tools/list",
            "params":{"_meta":{PV:"2027-01-01", CC:{}}}});
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(r["error"]["data"]["requested"], "2027-01-01");
        assert_eq!(r["id"], 6);
    }

    #[tokio::test]
    async fn non_string_protocol_version_is_invalid_params() {
        let msg = json!({"jsonrpc":"2.0","id":8,"method":"tools/list",
            "params":{"_meta":{PV: 20260728, CC:{}}}});
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn legacy_requests_ignore_unrelated_meta() {
        let msg = json!({"jsonrpc":"2.0","id":9,"method":"tools/list",
            "params":{"_meta":{"progressToken":"x"}}});
        let r = rpc(&server(), msg).await;
        assert!(r["result"].get("resultType").is_none());
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn notifications_get_no_response_and_ping_works() {
        let s = server();
        assert!(
            s.handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .await
                .is_none()
        );
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":7,"method":"ping"})).await;
        assert_eq!(r["id"], 7);
        assert_eq!(r["result"], json!({}));
    }

    #[tokio::test]
    async fn lists_tools_with_schemas_and_hints() {
        let r = rpc(
            &server(),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )
        .await;
        let tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "echo");
        assert_eq!(tools[0]["inputSchema"]["required"][0], "text");
        assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
        assert_eq!(tools[1]["annotations"]["readOnlyHint"], false);
    }

    #[tokio::test]
    async fn calls_tool_and_maps_errors_to_is_error() {
        let s = server();
        let ok = rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo","arguments":{"text":"oi"}}})).await;
        assert_eq!(ok["result"]["content"][0]["text"], "oi");
        assert_eq!(ok["result"]["isError"], false);

        let bad = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":{}}})).await;
        assert_eq!(bad["result"]["isError"], true);
        assert!(
            bad["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("invalid arguments")
        );
    }

    #[tokio::test]
    async fn unknown_tool_is_plain_text_without_is_error() {
        let r = rpc(
            &server(),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"nope"}}),
        )
        .await;
        assert_eq!(r["result"]["content"][0]["text"], "Unknown tool: nope");
        assert_eq!(r["result"]["isError"], false);
    }

    #[tokio::test]
    async fn read_only_blocks_mutating_tools_only() {
        let s = server().read_only(true);
        let blocked = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"wipe"}}),
        )
        .await;
        assert_eq!(blocked["result"]["isError"], true);
        let fine = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":{"text":"x"}}})).await;
        assert_eq!(fine["result"]["isError"], false);
    }

    #[tokio::test]
    async fn protocol_errors() {
        let s = server();
        assert_eq!(
            rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"x/y"})).await["error"]["code"],
            -32601
        );
        assert_eq!(rpc(&s, json!([1])).await["error"]["code"], -32600);
        assert_eq!(
            rpc(
                &s,
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}})
            )
            .await["error"]["code"],
            -32602
        );
    }

    #[tokio::test]
    async fn stdio_loop_writes_only_json_frames() {
        let s = server();
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
            "\n",
            "isto não é json\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
        );
        let mut out = Vec::new();
        s.serve(BufReader::new(input.as_bytes()), &mut out)
            .await
            .unwrap();

        let text = String::from_utf8(out).unwrap();
        let frames: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // ping, parse error, tools/list — a notificação e a linha vazia não geram saída.
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[1]["error"]["code"], -32700);
        assert!(
            frames.iter().all(|f| f["jsonrpc"] == "2.0"),
            "todo byte é frame JSON-RPC"
        );
    }

    #[test]
    fn budget_and_table_validation() {
        assert!(assert_tool_budget(TOOLS, 2).is_ok());
        assert_eq!(
            assert_tool_budget(TOOLS, 1),
            Err(ToolTableError::OverBudget { count: 2, max: 1 })
        );
        assert!(validate_tools(TOOLS).is_ok());

        let dup = [TOOLS[0], TOOLS[0]];
        assert_eq!(validate_tools(&dup), Err(ToolTableError::Duplicate("echo")));
        let bad = [ToolSpec {
            name: "x",
            description: "",
            input_schema: "[]",
            mutating: false,
        }];
        assert_eq!(validate_tools(&bad), Err(ToolTableError::BadSchema("x")));
    }
}
