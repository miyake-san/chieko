//! Servidor MCP de pesquisa. Contrato: `docs/rust-migration/handoff-07-mcp-servers.md` §3.2.
//!
//! Mudanças deliberadas em relação ao Python: `collect_source` valida a sessão **antes** de
//! buscar a URL (o Python buscava à toa) e o fetch passa pelo guarda SSRF/teto de bytes.

use std::sync::Arc;

use chieko_core::{ChiekoConfig, ResearchSession};
use chieko_research::{ReportGenerator, SourceCollector};
use chieko_store::{Db, SessionRepo, StoreError};
use chrono::Utc;
use kit_mcp::{
    Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, blocking, parse_args,
};
use kit_web_fetch::{FetchPolicy, Fetcher, HttpFetcher};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// Tools do servidor (idênticas ao Python; 5, não as 4 que o README citava).
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "create_research_session",
        description: "Create a new research session to organize your research.",
        input_schema: r#"{"type":"object","properties":{"title":{"type":"string","description":"Session title"},"description":{"type":"string","description":"Session description"}},"required":["title"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "list_research_sessions",
        description: "List all research sessions.",
        input_schema: r#"{"type":"object","properties":{}}"#,
        mutating: false,
    },
    ToolSpec {
        name: "add_research_note",
        description: "Add a note to a research session.",
        input_schema: r#"{"type":"object","properties":{"session_id":{"type":"string"},"note":{"type":"string"}},"required":["session_id","note"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "collect_source",
        description: "Fetch a URL and add it as a source to a research session.",
        input_schema: r#"{"type":"object","properties":{"session_id":{"type":"string"},"url":{"type":"string"}},"required":["session_id","url"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "generate_research_report",
        description: "Generate a Markdown research report for a session.",
        input_schema: r#"{"type":"object","properties":{"session_id":{"type":"string"}},"required":["session_id"]}"#,
        mutating: false,
    },
];

/// Identidade do servidor.
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-research-server",
    version: env!("CARGO_PKG_VERSION"),
};

#[derive(Deserialize)]
struct CreateArgs {
    title: String,
    description: Option<String>,
}

#[derive(Deserialize)]
struct NoteArgs {
    session_id: String,
    note: String,
}

#[derive(Deserialize)]
struct CollectArgs {
    session_id: String,
    url: String,
}

#[derive(Deserialize)]
struct SessionArgs {
    session_id: String,
}

/// Handler. Genérico no `Fetcher` para testar sem rede.
#[derive(Debug, Clone)]
pub struct ResearchHandler<F> {
    repo: SessionRepo,
    collector: Arc<SourceCollector<F>>,
}

impl<F> ResearchHandler<F> {
    /// Cria o handler.
    #[must_use]
    pub fn new(repo: SessionRepo, fetcher: F) -> Self {
        Self {
            repo,
            collector: Arc::new(SourceCollector::new(fetcher)),
        }
    }
}

fn session_id(raw: &str) -> Result<Uuid, ToolError> {
    Uuid::parse_str(raw).map_err(|e| ToolError::InvalidArguments(format!("session_id: {e}")))
}

/// `NotFound` vira a mensagem do Python (`Session {id} not found`).
fn store_error(err: StoreError) -> ToolError {
    match err {
        StoreError::NotFound {
            kind: "session",
            id,
        } => ToolError::Failed(format!("Session {id} not found")),
        other => ToolError::failed(other),
    }
}

impl<F: Fetcher + Send + Sync + 'static> ToolHandler for ResearchHandler<F> {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let repo = self.repo.clone();
        match name {
            "create_research_session" => {
                let a: CreateArgs = parse_args(args)?;
                blocking(move || {
                    let mut session = ResearchSession::new(a.title);
                    session.description = a.description;
                    repo.save(&session).map_err(store_error)?;
                    ToolOutput::json(
                        &json!({"session_id": session.id.to_string(), "title": session.title}),
                    )
                })
                .await
            }
            "list_research_sessions" => {
                blocking(move || {
                    let rows: Vec<Value> = repo
                        .list(None)
                        .map_err(store_error)?
                        .iter()
                        .map(|s| {
                            json!({"id": s.id.to_string(), "title": s.title,
                                   "status": s.status.as_str(), "source_count": s.sources.len()})
                        })
                        .collect();
                    ToolOutput::json(&rows)
                })
                .await
            }
            "add_research_note" => {
                let a: NoteArgs = parse_args(args)?;
                let id = session_id(&a.session_id)?;
                blocking(move || {
                    let session = repo
                        .add_note(id, &a.note, Utc::now())
                        .map_err(store_error)?;
                    Ok(ToolOutput::text(format!(
                        "Note added to session '{}'",
                        session.title
                    )))
                })
                .await
            }
            "collect_source" => {
                let a: CollectArgs = parse_args(args)?;
                let id = session_id(&a.session_id)?;
                // Valida a sessão ANTES de gastar uma requisição de rede.
                let probe = repo.clone();
                blocking(move || match probe.get(id).map_err(store_error)? {
                    Some(_) => Ok(()),
                    None => Err(ToolError::Failed(format!("Session {id} not found"))),
                })
                .await?;

                let source = self
                    .collector
                    .fetch_url(&a.url, Utc::now())
                    .await
                    .map_err(ToolError::failed)?;
                let title = source.title.clone();
                blocking(move || {
                    let session = repo
                        .add_source(id, source, Utc::now())
                        .map_err(store_error)?;
                    Ok(ToolOutput::text(format!(
                        "Source '{title}' added to session '{}'",
                        session.title
                    )))
                })
                .await
            }
            "generate_research_report" => {
                let a: SessionArgs = parse_args(args)?;
                let id = session_id(&a.session_id)?;
                blocking(move || match repo.get(id).map_err(store_error)? {
                    None => Ok(ToolOutput::text("Session not found.")),
                    Some(session) => Ok(ToolOutput::text(
                        ReportGenerator.generate(&session, Utc::now()),
                    )),
                })
                .await
            }
            other => Ok(ToolOutput::text(format!("Unknown tool: {other}"))),
        }
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Monta o servidor a partir de uma configuração.
///
/// # Errors
///
/// Falhas de diretório, banco ou cliente HTTP.
pub fn build(config: &ChiekoConfig) -> Result<Server<ResearchHandler<HttpFetcher>>, BoxError> {
    config.ensure_dirs()?;
    let repo = SessionRepo::new(Arc::new(Db::open(&config.db_path)?));
    let fetcher = HttpFetcher::new(FetchPolicy {
        allow_private_hosts: config.allow_private_hosts,
        user_agent: "Chieko-Research-Bot/0.1".to_owned(),
        ..FetchPolicy::default()
    })?;
    Ok(Server::new(INFO, TOOLS, ResearchHandler::new(repo, fetcher)).read_only(config.read_only))
}

/// [`build`] com a configuração do ambiente.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<ResearchHandler<HttpFetcher>>, BoxError> {
    build(&ChiekoConfig::from_env()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kit_web_fetch::{ContentKind, FetchError, Fetched};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Fetcher falso que conta as chamadas.
    struct Fake {
        calls: Arc<AtomicUsize>,
    }

    impl Fetcher for Fake {
        fn fetch(
            &self,
            url: &str,
        ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let url = url::Url::parse(url);
            async move {
                let url = url.map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
                Ok(Fetched {
                    url,
                    kind: ContentKind::Html,
                    body: "<title>Fonte</title><main>texto</main>".into(),
                })
            }
        }
    }

    fn handler() -> (ResearchHandler<Fake>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let repo = SessionRepo::new(Arc::new(Db::open_in_memory().unwrap()));
        (
            ResearchHandler::new(
                repo,
                Fake {
                    calls: Arc::clone(&calls),
                },
            ),
            calls,
        )
    }

    async fn call(
        h: &ResearchHandler<Fake>,
        name: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        h.call(name, args).await
    }

    #[test]
    fn tool_table_has_five_valid_tools() {
        kit_mcp::assert_tool_budget(TOOLS, 20).unwrap();
        kit_mcp::validate_tools(TOOLS).unwrap();
        assert_eq!(TOOLS.len(), 5);
    }

    #[tokio::test]
    async fn full_workflow() {
        let (h, calls) = handler();
        let created = call(
            &h,
            "create_research_session",
            json!({"title":"Rust","description":"d"}),
        )
        .await
        .unwrap();
        let sid = serde_json::from_str::<Value>(created.as_str()).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let note = call(
            &h,
            "add_research_note",
            json!({"session_id": sid, "note": "n1"}),
        )
        .await
        .unwrap();
        assert_eq!(note.as_str(), "Note added to session 'Rust'");

        let src = call(
            &h,
            "collect_source",
            json!({"session_id": sid, "url": "https://exemplo.org/a"}),
        )
        .await
        .unwrap();
        assert_eq!(src.as_str(), "Source 'Fonte' added to session 'Rust'");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let list: Value = serde_json::from_str(
            call(&h, "list_research_sessions", json!({}))
                .await
                .unwrap()
                .as_str(),
        )
        .unwrap();
        assert_eq!(list[0]["source_count"], 1);
        assert_eq!(list[0]["status"], "active");

        let report = call(&h, "generate_research_report", json!({"session_id": sid}))
            .await
            .unwrap();
        assert!(report.as_str().starts_with("# Research Report: Rust\n"));
        assert!(report.as_str().contains("n1") && report.as_str().contains("**Fonte**"));
    }

    #[tokio::test]
    async fn missing_session_semantics_match_python() {
        let (h, calls) = handler();
        let ghost = Uuid::new_v4().to_string();

        let report = call(&h, "generate_research_report", json!({"session_id": ghost}))
            .await
            .unwrap();
        assert_eq!(report.as_str(), "Session not found.", "texto, não erro");

        let err = call(
            &h,
            "add_research_note",
            json!({"session_id": ghost, "note": "x"}),
        )
        .await
        .unwrap_err();
        assert_eq!(err, ToolError::Failed(format!("Session {ghost} not found")));

        let err = call(
            &h,
            "collect_source",
            json!({"session_id": ghost, "url": "https://x.org"}),
        )
        .await
        .unwrap_err();
        assert_eq!(err, ToolError::Failed(format!("Session {ghost} not found")));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "nenhuma requisição de rede para sessão inexistente"
        );
    }

    #[tokio::test]
    async fn invalid_session_id_is_an_argument_error() {
        let (h, _) = handler();
        assert!(matches!(
            call(
                &h,
                "add_research_note",
                json!({"session_id": "x", "note": "n"})
            )
            .await,
            Err(ToolError::InvalidArguments(_))
        ));
    }
}
