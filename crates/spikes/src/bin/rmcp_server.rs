//! Servidor mínimo sobre `rmcp` 3.13 (macros `#[tool]`, transporte stdio). Mesmo contrato do
//! `kit_server` (2 tools: `echo` somente-leitura e `wipe` mutante).

use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars, serde, tool, tool_handler, tool_router,
    transport::stdio,
};

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct EchoArgs {
    /// Texto a devolver.
    text: String,
}

#[derive(Debug, Clone)]
struct SpikeServer {
    tool_router: ToolRouter<Self>,
}

#[tool_router(router = tool_router)]
impl SpikeServer {
    fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }

    /// Devolve o texto recebido.
    #[tool(name = "echo", annotations(read_only_hint = true))]
    async fn echo(&self, Parameters(args): Parameters<EchoArgs>) -> String {
        args.text
    }

    /// Apaga tudo (ferramenta mutante).
    #[tool(name = "wipe", annotations(read_only_hint = false))]
    async fn wipe(&self) -> String {
        "wiped".to_owned()
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SpikeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("spike-rmcp", "0.0.1"))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let service = SpikeServer::new().serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
