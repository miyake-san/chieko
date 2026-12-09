//! API HTTP do Chieko. Contrato: `docs/rust-migration/handoff-08-apps-cli-web.md` §3.
//!
//! Mantém as 6 rotas do FastAPI, o formato de erro `{"detail": ...}` e os status 201/204/404.
//! Mudanças deliberadas: WEB-1 (token), WEB-2 (limite de corpo de 1 MiB), WEB-3 (busca segura,
//! sem 500), WEB-4 (limites validados) — erros de validação são `422 {"detail": "<texto>"}`,
//! mais simples que a lista do Pydantic (D-app-2).

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use chieko_core::{KnowledgeItem, Tag, time::format_ts};
use chieko_store::Vault;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// Tamanho máximo do corpo de uma requisição (WEB-2).
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Estado compartilhado.
#[derive(Debug, Clone)]
pub struct AppState {
    vault: Arc<Vault>,
    token: Option<Arc<str>>,
}

impl AppState {
    /// `token`: se presente, toda rota exceto `/health` exige `Authorization: Bearer <token>`.
    #[must_use]
    pub fn new(vault: Arc<Vault>, token: Option<String>) -> Self {
        Self {
            vault,
            token: token.map(Arc::from),
        }
    }
}

/// Monta o roteador.
pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/knowledge", get(list).post(create))
        .route("/knowledge/search", get(search))
        .route("/knowledge/{id}", get(fetch).delete(remove))
        .layer(middleware::from_fn_with_state(state.clone(), require_token));
    Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({"status": "ok", "service": "chieko-api"})) }),
        )
        .merge(protected)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

/// Erro de API no formato do FastAPI: `{"detail": "..."}`.
#[derive(Debug)]
struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}

impl ApiError {
    fn invalid(detail: impl Into<String>) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, detail.into())
    }

    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "Knowledge item not found".to_owned())
    }

    fn internal(err: impl std::fmt::Display) -> Self {
        tracing::error!("erro interno: {err}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".to_owned(),
        )
    }
}

/// Comparação em tempo constante (evita vazar o token por timing).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn require_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    let Some(expected) = state.token.as_deref() else {
        return next.run(request).await;
    };
    let supplied = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if constant_time_eq(supplied.as_bytes(), expected.as_bytes()) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"detail": "Unauthorized"})),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    title: String,
    content: String,
    summary: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Resposta de item — **sem `content`**, como no contrato original.
#[derive(Debug, Serialize)]
struct KnowledgeResponse {
    id: String,
    title: String,
    summary: Option<String>,
    tags: Vec<String>,
    created_at: String,
    updated_at: String,
}

impl From<&KnowledgeItem> for KnowledgeResponse {
    fn from(item: &KnowledgeItem) -> Self {
        Self {
            id: item.id.to_string(),
            title: item.title.clone(),
            summary: item.summary.clone(),
            tags: item.tag_names().map(str::to_owned).collect(),
            created_at: format_ts(item.created_at),
            updated_at: format_ts(item.updated_at),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Page {
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_list_limit")]
    limit: usize,
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: String,
    #[serde(default = "default_search_limit")]
    limit: usize,
}

fn default_list_limit() -> usize {
    20
}

fn default_search_limit() -> usize {
    10
}

fn check_limit(limit: usize) -> Result<usize, ApiError> {
    if (1..=100).contains(&limit) {
        Ok(limit)
    } else {
        Err(ApiError::invalid("limit must be between 1 and 100"))
    }
}

/// SQLite é síncrono: roda fora das threads do runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, chieko_store::StoreError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)
}

fn parse_id(raw: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(raw).map_err(|_| ApiError::invalid("item_id must be a valid UUID"))
}

async fn create(
    State(s): State<AppState>,
    Json(body): Json<CreateBody>,
) -> Result<(StatusCode, Json<KnowledgeResponse>), ApiError> {
    let mut item = KnowledgeItem::new(body.title, body.content);
    item.summary = body.summary;
    item.tags = body.tags.into_iter().map(Tag::new).collect();
    let vault = Arc::clone(&s.vault);
    let saved = blocking(move || vault.add_item(&item).map(|()| item)).await?;
    Ok((StatusCode::CREATED, Json(KnowledgeResponse::from(&saved))))
}

async fn list(
    State(s): State<AppState>,
    Query(page): Query<Page>,
) -> Result<Json<Vec<KnowledgeResponse>>, ApiError> {
    let limit = check_limit(page.limit)?;
    let vault = Arc::clone(&s.vault);
    let items = blocking(move || vault.list_items(page.offset, limit)).await?;
    Ok(Json(items.iter().map(KnowledgeResponse::from).collect()))
}

async fn search(
    State(s): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<Vec<KnowledgeResponse>>, ApiError> {
    let limit = check_limit(params.limit)?;
    let vault = Arc::clone(&s.vault);
    let items = blocking(move || vault.search(&params.q, limit)).await?;
    Ok(Json(items.iter().map(KnowledgeResponse::from).collect()))
}

async fn fetch(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<KnowledgeResponse>, ApiError> {
    let id = parse_id(&id)?;
    let vault = Arc::clone(&s.vault);
    match blocking(move || vault.get_item(id)).await? {
        Some(item) => Ok(Json(KnowledgeResponse::from(&item))),
        None => Err(ApiError::not_found()),
    }
}

async fn remove(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let vault = Arc::clone(&s.vault);
    if blocking(move || vault.delete_item(id)).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Method};
    use tower::ServiceExt;

    fn app(token: Option<&str>) -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(&dir.path().join("v"), &dir.path().join("d.db")).unwrap();
        (
            dir,
            router(AppState::new(Arc::new(vault), token.map(str::to_owned))),
        )
    }

    async fn send(
        app: &Router,
        method: Method,
        uri: &str,
        body: Option<serde_json::Value>,
        token: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        let mut req = axum::http::Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn health_and_full_crud_contract() {
        let (_d, app) = app(None);
        assert_eq!(
            send(&app, Method::GET, "/health", None, None).await,
            (
                StatusCode::OK,
                json!({"status":"ok","service":"chieko-api"})
            )
        );

        let (status, created) = send(
            &app,
            Method::POST,
            "/knowledge",
            Some(json!({"title":"Rust","content":"corpo secreto","summary":"s","tags":["a"]})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(created["tags"], json!(["a"]));
        assert!(
            created.get("content").is_none(),
            "a resposta nunca inclui content"
        );
        let id = created["id"].as_str().unwrap().to_owned();

        let (_, got) = send(&app, Method::GET, &format!("/knowledge/{id}"), None, None).await;
        assert_eq!(got["title"], "Rust");
        let (_, listed) = send(&app, Method::GET, "/knowledge", None, None).await;
        assert_eq!(listed.as_array().unwrap().len(), 1);
        let (_, found) = send(&app, Method::GET, "/knowledge/search?q=secreto", None, None).await;
        assert_eq!(found[0]["id"], id);

        assert_eq!(
            send(
                &app,
                Method::DELETE,
                &format!("/knowledge/{id}"),
                None,
                None
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            send(
                &app,
                Method::DELETE,
                &format!("/knowledge/{id}"),
                None,
                None
            )
            .await,
            (
                StatusCode::NOT_FOUND,
                json!({"detail":"Knowledge item not found"})
            )
        );
        assert_eq!(
            send(&app, Method::GET, &format!("/knowledge/{id}"), None, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn search_with_hostile_syntax_is_not_a_500_web3() {
        let (_d, app) = app(None);
        for q in ["C%2B%2B", "foo-bar", "%22aberta", "AND"] {
            let (status, _) = send(
                &app,
                Method::GET,
                &format!("/knowledge/search?q={q}"),
                None,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{q}");
        }
    }

    #[tokio::test]
    async fn validation_errors_are_422_with_detail_web4() {
        let (_d, app) = app(None);
        for uri in [
            "/knowledge?limit=0",
            "/knowledge?limit=101",
            "/knowledge/search?q=x&limit=0",
            "/knowledge/nao-uuid",
        ] {
            let (status, body) = send(&app, Method::GET, uri, None, None).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
            assert!(body["detail"].is_string());
        }
        assert_eq!(
            send(&app, Method::GET, "/knowledge?offset=-1", None, None)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn token_protects_everything_but_health_web1() {
        let (_d, app) = app(Some("s3cret"));
        assert_eq!(
            send(&app, Method::GET, "/health", None, None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            send(&app, Method::GET, "/knowledge", None, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(&app, Method::GET, "/knowledge", None, Some("errado"))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(
                &app,
                Method::POST,
                "/knowledge",
                Some(json!({"title":"a","content":"b"})),
                None
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(
                &app,
                Method::DELETE,
                &format!("/knowledge/{}", Uuid::new_v4()),
                None,
                None
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(&app, Method::GET, "/knowledge", None, Some("s3cret"))
                .await
                .0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn oversized_body_is_rejected_web2() {
        let (_d, app) = app(None);
        let big = "x".repeat(MAX_BODY_BYTES + 10);
        let (status, _) = send(
            &app,
            Method::POST,
            "/knowledge",
            Some(json!({"title":"a","content":big})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn constant_time_eq_basics() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
