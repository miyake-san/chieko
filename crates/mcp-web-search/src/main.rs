//! `chieko-web-search-server`: MCP stdio com `fetch_page`.

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    kit_mcp::run_stdio_server(chieko_mcp_web_search::build_from_env).await
}
