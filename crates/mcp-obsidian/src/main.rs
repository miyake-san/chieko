//! `chieko-obsidian-server`: MCP stdio de notas de um vault Obsidian.

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_obsidian::build_from_env).await
}
