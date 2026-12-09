//! `chieko-filesystem-server`: MCP stdio de arquivos confinado ao vault.

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_filesystem::build_from_env).await
}
