//! `chieko-knowledge-server`: MCP stdio sobre o vault de conhecimento.

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_knowledge::build_from_env).await
}
