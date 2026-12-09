//! `chieko-harness-server`: MCP stdio do modo harness (pesquisa dirigida por máquina de estados).

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_harness::build_from_env).await
}
