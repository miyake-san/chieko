//! Servidor MCP sobre **stdio** atrás de uma costura estável ([`Server`], [`ToolSpec`],
//! [`ToolHandler`]).
//!
//! Conforme a [ADR-012](../../../docs/adr/ADR-012-binary-topology-and-mcp-transport.md), o crate
//! delega o protocolo ao SDK oficial `rmcp` 3.13 (`rmcp_engine`), preservando o contrato do
//! produto sem expor tipos do SDK aos seis servidores.
//!
//! Garantias:
//!
//! - **stdout limpo**: só frames JSON-RPC (uma linha por mensagem). Logs vão para stderr
//!   ([`init_stderr_tracing`]).
//! - **orçamento de tools** ([`assert_tool_budget`], ADR-001) e **modo somente-leitura**
//!   (tools `mutating` recusadas com `isError: true`).
//! - **tool desconhecida**: devolve texto `"Unknown tool: {name}"` com `isError: false`, por paridade
//!   com o legado Python (D-mcp-2 / R9).
//! - **schemas preservados**: `tools/list` publica os schemas estáticos de [`ToolSpec`] sem
//!   injetar `$schema`, com `readOnlyHint` derivado de `!mutating` e `serverInfo` explícito.
//! - **dual-era**: legacy (`initialize` de `2024-11-05` a `2025-11-25`) e moderna
//!   (`2026-07-28`, `server/discover` + `_meta`, erro `-32022`).

use std::{future::Future, sync::Arc};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite};

mod rmcp_engine;

/// Revisões *legacy* (com `initialize`) que este servidor fala (mais nova por último).
pub const SUPPORTED_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// Todas as revisões suportadas pelo servidor (legacy + modern).
/// Usado em `server/discover` (`supportedVersions`) e no erro `-32022` (`data.supported`).
pub const ALL_SUPPORTED_PROTOCOLS: &[&str] = &[
    "2024-11-05",
    "2025-03-26",
    "2025-06-18",
    "2025-11-25",
    "2026-07-28",
];

/// Revisões *modern* (versão por requisição, sem `initialize`).
pub const MODERN_PROTOCOLS: &[&str] = &["2026-07-28"];

/// Código do `UnsupportedProtocolVersionError` (spec `2026-07-28`, página de versionamento).
pub const UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;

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

    pub(crate) fn into_string(self) -> String {
        self.0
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

/// Identidade do servidor, devolvida em `initialize` e `server/discover`.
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
    handler: Arc<H>,
}

impl<H: ToolHandler + Send + Sync + 'static> Server<H> {
    /// Cria o servidor. Verifique o orçamento/schemas nos testes do crate do servidor com
    /// [`assert_tool_budget`] e [`validate_tools`].
    #[must_use]
    pub fn new(info: ServerInfo, tools: &'static [ToolSpec], handler: H) -> Self {
        Self {
            info,
            tools,
            read_only: false,
            handler: Arc::new(handler),
        }
    }

    /// Ativa/desativa o modo somente-leitura (tools `mutating` passam a ser recusadas).
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Processa uma mensagem JSON-RPC em processo. `None` para notificações (sem resposta).
    pub async fn handle(&self, message: Value) -> Option<Value> {
        self.handle_impl(message).await
    }

    /// Laço de serviço sobre qualquer leitor/escritor: uma mensagem JSON por linha.
    ///
    /// # Errors
    ///
    /// Erros de I/O na leitura/escrita ou falha fatal do transporte.
    pub async fn serve<R, W>(&self, reader: R, writer: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        self.serve_impl(reader, writer).await
    }

    /// [`Server::serve`] sobre o stdin/stdout do processo.
    ///
    /// # Errors
    ///
    /// Erros de I/O ou falha fatal do transporte.
    pub async fn serve_stdio(&self) -> std::io::Result<()> {
        self.serve_stdio_impl().await
    }
}

pub(crate) fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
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
/// # async fn demo<H: ToolHandler + Send + Sync + 'static>(build: impl FnOnce() -> Result<Server<H>, String>) {
/// let _code = kit_mcp::run_stdio_server(build).await;
/// # }
/// ```
pub async fn run_stdio_server<H, E>(
    build: impl FnOnce() -> Result<Server<H>, E>,
) -> std::process::ExitCode
where
    H: ToolHandler + Send + Sync + 'static,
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
    use tokio::io::BufReader;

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

    fn init_msg(id: u64, version: &str) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "0.0.1" }
            }
        })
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
    async fn initialize_negotiates_protocol_version() {
        let s = server();
        for &version in SUPPORTED_PROTOCOLS {
            let r = rpc(&s, init_msg(1, version)).await;
            assert_eq!(r["result"]["protocolVersion"], version);
            assert_eq!(r["result"]["serverInfo"]["name"], "t");
            assert_eq!(r["result"]["serverInfo"]["version"], "0.0.1");
            assert!(r["result"]["capabilities"]["tools"].is_object());
            // legacy não carrega resultType
            assert!(r["result"].get("resultType").is_none());
        }
        // versão desconhecida → a mais nova com handshake que sabemos
        let r = rpc(&s, init_msg(2, "2099-01-01")).await;
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
        assert!(r["result"].get("resultType").is_none());
    }

    #[tokio::test]
    async fn discover_announces_all_supported_versions_k1() {
        let s = server();
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "server/discover",
            "params": { "_meta": { PV: "2026-07-28", CC: {} } }
        });
        let r = rpc(&s, msg).await;
        assert_eq!(r["id"], 3);
        assert_eq!(r["result"]["resultType"], "complete");
        assert_eq!(
            r["result"]["supportedVersions"],
            json!(ALL_SUPPORTED_PROTOCOLS)
        );
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert_eq!(
            r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "t"
        );
    }

    #[tokio::test]
    async fn discover_with_unsupported_version_returns_32022_with_all_supported_k1() {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "server/discover",
            "params": { "_meta": { PV: "2099-01-01", CC: {} } }
        });
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(
            r["error"]["data"]["supported"],
            json!(ALL_SUPPORTED_PROTOCOLS)
        );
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
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/list",
            "params": { "_meta": { PV: "2026-07-28" } }
        });
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn modern_request_with_unknown_version_returns_32022_with_all_supported_k1() {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/list",
            "params": { "_meta": { PV: "2027-01-01", CC: {} } }
        });
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(r["error"]["data"]["requested"], "2027-01-01");
        assert_eq!(
            r["error"]["data"]["supported"],
            json!(ALL_SUPPORTED_PROTOCOLS)
        );
        assert_eq!(r["id"], 6);
    }

    #[tokio::test]
    async fn non_string_protocol_version_is_invalid_params() {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/list",
            "params": { "_meta": { PV: 20260728, CC: {} } }
        });
        let r = rpc(&server(), msg).await;
        assert_eq!(r["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn notifications_get_no_response_and_legacy_ping_works() {
        let s = server();
        assert!(
            s.handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .await
                .is_none()
        );
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"ping"})).await;
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"], json!({}));
    }

    #[tokio::test]
    async fn lists_tools_with_schemas_and_hints_and_no_dollar_schema() {
        let r = rpc(&server(), modern("tools/list", json!({}))).await;
        let tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "echo");
        assert_eq!(tools[0]["inputSchema"]["required"][0], "text");
        assert!(
            tools[0]["inputSchema"].get("$schema").is_none(),
            "R9: não injeta $schema"
        );
        assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
        assert_eq!(tools[1]["annotations"]["readOnlyHint"], false);
        assert_eq!(r["result"]["resultType"], "complete");
    }

    #[tokio::test]
    async fn calls_tool_and_maps_errors_to_is_error() {
        let s = server();
        let ok = rpc(
            &s,
            modern(
                "tools/call",
                json!({"name":"echo","arguments":{"text":"oi"}}),
            ),
        )
        .await;
        assert_eq!(ok["result"]["content"][0]["text"], "oi");
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["resultType"], "complete");

        let bad = rpc(
            &s,
            modern("tools/call", json!({"name":"echo","arguments":{}})),
        )
        .await;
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
        let r = rpc(&server(), modern("tools/call", json!({"name":"nope"}))).await;
        assert_eq!(r["result"]["content"][0]["text"], "Unknown tool: nope");
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(r["result"]["resultType"], "complete");
    }

    #[tokio::test]
    async fn read_only_blocks_mutating_tools_only() {
        let s = server().read_only(true);
        let blocked = rpc(&s, modern("tools/call", json!({"name":"wipe"}))).await;
        assert_eq!(blocked["result"]["isError"], true);
        let fine = rpc(
            &s,
            modern(
                "tools/call",
                json!({"name":"echo","arguments":{"text":"x"}}),
            ),
        )
        .await;
        assert_eq!(fine["result"]["isError"], false);
    }

    #[tokio::test]
    async fn protocol_errors() {
        let s = server();
        assert_eq!(rpc(&s, json!([1])).await["error"]["code"], -32600);
        // tools/call sem `name` -> -32602 (invalid params)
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
        let input = format!(
            "{}\n\nisto não é json\n{}\n{}\n",
            init_msg(1, "2025-06-18"),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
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
        // rmcp ignora JSON malformado em silêncio e segue atendendo a sessão.
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(frames[1]["result"]["tools"].as_array().unwrap().len(), 2);
        assert!(
            frames.iter().all(|f| f["jsonrpc"] == "2.0"),
            "todo byte é frame JSON-RPC"
        );
    }

    #[tokio::test]
    async fn rmcp_stdio_rejects_bare_requests_without_initialize_or_meta() {
        let s = server();
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"echo\"}}\n",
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
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["error"]["code"], -32602);
        assert_eq!(frames[1]["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn serve_legacy_and_modern_sessions_end_to_end() {
        let s = server().read_only(true);
        let legacy_input = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            init_msg(1, "2024-11-05"),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo","arguments":{"text":"ok"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"wipe"}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"missing"}}),
        );
        let mut legacy_out = Vec::new();
        s.serve(BufReader::new(legacy_input.as_bytes()), &mut legacy_out)
            .await
            .unwrap();
        let legacy_frames: Vec<Value> = String::from_utf8(legacy_out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(legacy_frames.len(), 5);
        assert_eq!(legacy_frames[0]["result"]["protocolVersion"], "2024-11-05");
        let list_tools = legacy_frames[1]["result"]["tools"].as_array().unwrap();
        assert!(
            list_tools
                .iter()
                .all(|t| t["inputSchema"].get("$schema").is_none())
        );
        assert_eq!(list_tools[0]["annotations"]["readOnlyHint"], true);
        assert_eq!(list_tools[1]["annotations"]["readOnlyHint"], false);
        assert_eq!(legacy_frames[2]["result"]["content"][0]["text"], "ok");
        assert_eq!(legacy_frames[2]["result"]["isError"], false);
        assert_eq!(legacy_frames[3]["result"]["isError"], true);
        assert_eq!(
            legacy_frames[4]["result"]["content"][0]["text"],
            "Unknown tool: missing"
        );
        assert_eq!(legacy_frames[4]["result"]["isError"], false);

        let modern_input = format!(
            "{}\n{}\n{}\n{}\n",
            json!({"jsonrpc":"2.0","id":10,"method":"server/discover","params":{"_meta":{PV:"2026-07-28",CC:{}}}}),
            json!({"jsonrpc":"2.0","id":11,"method":"ping","params":{"_meta":{PV:"2026-07-28",CC:{}}}}),
            json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"_meta":{PV:"2026-07-28",CC:{}},"name":"echo","arguments":{"text":"hi"}}}),
            json!({"jsonrpc":"2.0","id":13,"method":"tools/list","params":{"_meta":{PV:"2099-01-01",CC:{}}}}),
        );
        let mut modern_out = Vec::new();
        s.serve(BufReader::new(modern_input.as_bytes()), &mut modern_out)
            .await
            .unwrap();
        let modern_frames: Vec<Value> = String::from_utf8(modern_out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(modern_frames.len(), 4);
        assert_eq!(modern_frames[0]["result"]["resultType"], "complete");
        // Em rmcp 3.13, `ping` responde `{}` mesmo quando recebe `_meta` moderno (achado K2).
        assert_eq!(modern_frames[1]["result"], json!({}));
        assert_eq!(modern_frames[2]["result"]["resultType"], "complete");
        assert_eq!(modern_frames[2]["result"]["content"][0]["text"], "hi");
        assert_eq!(
            modern_frames[3]["error"]["code"],
            UNSUPPORTED_PROTOCOL_VERSION
        );
        assert_eq!(
            modern_frames[3]["error"]["data"]["supported"],
            json!(ALL_SUPPORTED_PROTOCOLS)
        );
        assert_eq!(modern_frames[3]["error"]["data"]["requested"], "2099-01-01");
    }

    #[tokio::test]
    async fn helpers_and_malformed_schema_validation() {
        let json_out = ToolOutput::json(&json!({"ok": true, "n": 1})).unwrap();
        let parsed: Value = serde_json::from_str(json_out.as_str()).unwrap();
        assert_eq!(parsed, json!({"ok": true, "n": 1}));

        let ok = blocking(|| Ok(ToolOutput::text("done"))).await.unwrap();
        assert_eq!(ok.as_str(), "done");
        let panicked = blocking::<()>(|| panic!("boom")).await;
        assert!(matches!(panicked, Err(ToolError::Failed(_))));

        let s = server();
        let unknown_method = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":99,"method":"foo/bar","params":{}}),
        )
        .await;
        assert!(unknown_method.get("error").is_some());

        let invalid_json = [ToolSpec {
            name: "bad",
            description: "",
            input_schema: "{not json",
            mutating: false,
        }];
        assert_eq!(
            validate_tools(&invalid_json),
            Err(ToolTableError::BadSchema("bad"))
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
