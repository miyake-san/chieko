//! `chieko-research-server`: MCP stdio de sessões de pesquisa.

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_research::build_from_env).await
}
