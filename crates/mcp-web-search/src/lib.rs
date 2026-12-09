//! Servidor MCP `fetch_page`. Contrato: `docs/rust-migration/handoff-07-mcp-servers.md` §3.3.
//!
//! Apesar do nome herdado, **não há busca**: só leitura de uma URL. Qualquer falha vira JSON
//! `{"error": ...}` **sem** `isError` (paridade com o Python — D-mcp-2).
//!
//! Nota de dependência: este crate importa `chieko-research` apenas pelo `SourceCollector`; a
//! extração para um crate só de coleta fica para quando houver um segundo consumidor.

use chieko_core::{ChiekoConfig, time::format_ts};
use chieko_research::SourceCollector;
use chrono::Utc;
use kit_mcp::{Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, parse_args};
use kit_web_fetch::{FetchPolicy, Fetcher, HttpFetcher};
use serde::Deserialize;
use serde_json::{Value, json};

/// Tool única.
pub const TOOLS: &[ToolSpec] = &[ToolSpec {
    name: "fetch_page",
    description: "Fetch the content of a web page and return its text, title, and metadata.",
    input_schema: r#"{"type":"object","properties":{"url":{"type":"string","description":"The URL to fetch"}},"required":["url"]}"#,
    mutating: false,
}];

/// Identidade do servidor.
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-web-search-server",
    version: env!("CARGO_PKG_VERSION"),
};

/// Máximo de **code points** do conteúdo devolvido (como o `[:5000]` do Python).
pub const MAX_CONTENT_CHARS: usize = 5000;

#[derive(Deserialize)]
struct FetchArgs {
    url: String,
}

/// Handler de `fetch_page`.
#[derive(Debug, Clone)]
pub struct WebHandler<F> {
    collector: SourceCollector<F>,
}

impl<F> WebHandler<F> {
    /// Cria o handler.
    #[must_use]
    pub fn new(fetcher: F) -> Self {
        Self {
            collector: SourceCollector::new(fetcher),
        }
    }
}

impl<F: Fetcher + Send + Sync + 'static> ToolHandler for WebHandler<F> {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        if name != "fetch_page" {
            return Ok(ToolOutput::text(format!("Unknown tool: {name}")));
        }
        let FetchArgs { url } = parse_args(args)?;
        let payload = match self.collector.fetch_url(&url, Utc::now()).await {
            Ok(source) => json!({
                "title": source.title,
                "url": source.url,
                "author": source.author,
                "content": source.raw_content.unwrap_or_default().chars().take(MAX_CONTENT_CHARS).collect::<String>(),
                "accessed_at": format_ts(source.accessed_at),
            }),
            Err(err) => json!({"error": err.to_string()}),
        };
        ToolOutput::json(&payload)
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Monta o servidor.
///
/// # Errors
///
/// Falha ao construir o cliente HTTP.
pub fn build(config: &ChiekoConfig) -> Result<Server<WebHandler<HttpFetcher>>, BoxError> {
    let fetcher = HttpFetcher::new(FetchPolicy {
        allow_private_hosts: config.allow_private_hosts,
        user_agent: "Chieko-Research-Bot/0.1".to_owned(),
        ..FetchPolicy::default()
    })?;
    Ok(Server::new(INFO, TOOLS, WebHandler::new(fetcher)).read_only(config.read_only))
}

/// [`build`] com a configuração do ambiente.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<WebHandler<HttpFetcher>>, BoxError> {
    build(&ChiekoConfig::from_env()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kit_web_fetch::{ContentKind, FetchError, Fetched};

    struct Canned(Result<String, FetchError>);

    impl Fetcher for Canned {
        fn fetch(
            &self,
            url: &str,
        ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
            let result = self.0.clone().map(|body| Fetched {
                url: url::Url::parse(url).unwrap(),
                kind: ContentKind::Html,
                body,
            });
            async move { result }
        }
    }

    async fn fetch(body: Result<String, FetchError>) -> Value {
        let handler = WebHandler::new(Canned(body));
        let out = handler
            .call("fetch_page", json!({"url": "https://exemplo.org/p"}))
            .await
            .unwrap();
        serde_json::from_str(out.as_str()).unwrap()
    }

    #[test]
    fn table_is_valid() {
        kit_mcp::validate_tools(TOOLS).unwrap();
        assert_eq!(TOOLS.len(), 1);
    }

    #[tokio::test]
    async fn returns_title_author_and_truncated_content_by_code_points() {
        let long = "é".repeat(MAX_CONTENT_CHARS + 100);
        let html =
            format!(r#"<title>T</title><meta name="author" content="Ada"><main>{long}</main>"#);
        let v = fetch(Ok(html)).await;
        assert_eq!(
            (v["title"].as_str(), v["author"].as_str()),
            (Some("T"), Some("Ada"))
        );
        assert_eq!(
            v["content"].as_str().unwrap().chars().count(),
            MAX_CONTENT_CHARS
        );
        assert_eq!(v["url"], "https://exemplo.org/p");
        assert!(v["accessed_at"].as_str().unwrap().ends_with("+00:00"));
    }

    #[tokio::test]
    async fn failures_become_error_json_not_is_error() {
        let v = fetch(Err(FetchError::Blocked(
            "endereço não permitido: 127.0.0.1".into(),
        )))
        .await;
        assert!(v["error"].as_str().unwrap().contains("127.0.0.1"));
        assert!(v.get("title").is_none());
    }

    #[tokio::test]
    async fn unknown_tool_is_text() {
        let handler = WebHandler::new(Canned(Ok(String::new())));
        assert_eq!(
            handler.call("x", json!({})).await.unwrap().as_str(),
            "Unknown tool: x"
        );
    }
}
