//! Servidor mínimo sobre `kit-mcp` (2 tools: `echo` somente-leitura e `wipe` mutante). Mesmo
//! contrato do `rmcp_server`, para a matriz do spike 0.5 comparar os dois por stdio.

use kit_mcp::{Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec};
use serde_json::Value;

const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "echo",
        description: "Devolve o texto recebido.",
        input_schema: r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"#,
        mutating: false,
    },
    ToolSpec {
        name: "wipe",
        description: "Apaga tudo (ferramenta mutante).",
        input_schema: r#"{"type":"object","properties":{}}"#,
        mutating: true,
    },
];

struct Handler;

impl ToolHandler for Handler {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        match name {
            "echo" => {
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ToolError::InvalidArguments("text".to_owned()))?;
                Ok(ToolOutput::text(text))
            }
            "wipe" => Ok(ToolOutput::text("wiped")),
            other => Err(ToolError::failed(format!("tool desconhecida: {other}"))),
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(|| {
        Ok::<_, String>(Server::new(
            ServerInfo {
                name: "spike-kit",
                version: "0.0.1",
            },
            TOOLS,
            Handler,
        ))
    })
    .await
}
