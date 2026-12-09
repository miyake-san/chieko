//! API HTTP do Chieko. Contrato: `docs/rust-migration/handoff-08-apps-cli-web.md` §3.
//!
//! Mantém as 6 rotas do FastAPI, o formato de erro `{"detail": ...}` e os status 201/204/404.
//! Mudanças deliberadas: WEB-1 (token), WEB-2 (limite de corpo de 1 MiB), WEB-3 (busca segura,
//! sem 500), WEB-4 (limites validados) — erros de validação são `422 {"detail": "<texto>"}`,
//! mais simples que a lista do Pydantic (D-app-2).

use std::{net::IpAddr, sync::Arc};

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
    host_guard: Option<HostGuard>,
}

impl AppState {
    /// `token`: se presente, toda rota exceto `/health` exige `Authorization: Bearer <token>`.
    ///
    /// Um token **vazio** é tratado como ausente (nunca vira "senha em branco").
    #[must_use]
    pub fn new(vault: Arc<Vault>, token: Option<String>) -> Self {
        Self {
            vault,
            token: token.filter(|t| !t.is_empty()).map(Arc::from),
            host_guard: None,
        }
    }

    /// Liga a validação defensiva de `Host`/`Origin` (veja [`HostGuard`]) em **todas** as rotas,
    /// inclusive `/health`. `None` desliga.
    #[must_use]
    pub fn with_host_guard(mut self, guard: Option<HostGuard>) -> Self {
        self.host_guard = guard;
        self
    }
}

/// Recusa de bind: o processo não deve nem tentar escutar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError {
    /// Endereço fora de loopback sem `CHIEKO_WEB_TOKEN` (WEB-1).
    TokenRequired(IpAddr),
}

impl std::fmt::Display for BindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TokenRequired(host) => write!(
                f,
                "recusando escutar em {host} sem autenticação: defina CHIEKO_WEB_TOKEN (WEB-1)"
            ),
        }
    }
}

impl std::error::Error for BindError {}

/// Política de bind (WEB-1, ADR-013 R3): só loopback pode escutar sem token.
///
/// "Loopback" é `127.0.0.0/8` ou `::1`. `0.0.0.0`, `::`, qualquer IP de LAN e **também**
/// `::ffff:127.0.0.1` (que `IpAddr::is_loopback` não reconhece) exigem token: falha fechada.
/// Token vazio conta como ausente.
///
/// # Errors
///
/// [`BindError::TokenRequired`] se `host` não é loopback e não há token não vazio.
pub fn validate_bind(host: IpAddr, token: Option<&str>) -> Result<(), BindError> {
    if host.is_loopback() || token.is_some_and(|t| !t.is_empty()) {
        Ok(())
    } else {
        Err(BindError::TokenRequired(host))
    }
}

/// Validação defensiva de `Host` e `Origin` contra **DNS rebinding** e requisições de páginas
/// de terceiros contra a API local.
///
/// Por que existe: loopback não é fronteira de segurança contra o navegador. Uma página em
/// `evil.example` cujo DNS passa a apontar para `127.0.0.1` consegue chamar `127.0.0.1:8080`
/// (e ler a resposta, pois do ponto de vista do navegador é a mesma origem) — mas o cabeçalho
/// `Host` continua sendo `evil.example`. Conferir `Host` contra uma lista fecha esse caminho.
///
/// Regras:
/// - `Host`: se presente, o *nome* (sem porta, sem ponto final, sem diferença de caixa) precisa
///   estar na lista; qualquer porta é aceita. Ausente → aceito (HTTP/1.0 e clientes não
///   navegador; um rebinding sempre envia `Host`).
/// - `Origin`: se presente, precisa ser `http(s)://<nome da lista>[:porta]`; `null` e qualquer
///   outra coisa → 403. Ausente → aceito (clientes que não são navegador).
/// - Violação → `403 {"detail": "..."}`.
///
/// Fora do escopo: a API **não** envia cabeçalhos CORS, então o navegador já bloqueia leituras
/// cross-origin legítimas; isto cobre o caso em que o `Host` é forjado por rebinding. Não
/// substitui o token (WEB-1) quando o bind é fora de loopback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostGuard {
    hosts: Arc<[String]>,
}

impl HostGuard {
    /// Nomes de loopback: `localhost`, `127.0.0.1` e `::1`.
    #[must_use]
    pub fn loopback() -> Self {
        Self::new(["localhost", "127.0.0.1", "::1"])
    }

    /// Lista explícita de nomes (sem porta). IPv6 pode vir com ou sem colchetes.
    #[must_use]
    pub fn new<I, S>(hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let hosts: Vec<String> = hosts
            .into_iter()
            .map(|h| {
                h.as_ref()
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .trim_end_matches('.')
                    .to_ascii_lowercase()
            })
            .filter(|h| !h.is_empty())
            .collect();
        Self {
            hosts: Arc::from(hosts),
        }
    }

    /// Resolve a política a partir de `CHIEKO_WEB_ALLOWED_HOSTS` e do endereço de bind:
    ///
    /// | valor | bind em loopback | bind fora de loopback |
    /// |---|---|---|
    /// | ausente/vazio | [`HostGuard::loopback`] | sem guard (o token é a fronteira) |
    /// | `*` | sem guard | sem guard |
    /// | `a.com,b.com` | só esses nomes | só esses nomes |
    #[must_use]
    pub fn from_config(allowed_hosts: Option<&str>, bind: IpAddr) -> Option<Self> {
        match allowed_hosts.map(str::trim).filter(|v| !v.is_empty()) {
            Some("*") => None,
            Some(list) => Some(Self::new(list.split(','))),
            None if bind.is_loopback() => Some(Self::loopback()),
            None => None,
        }
    }

    fn allows_host_header(&self, value: &str) -> bool {
        authority_host(value).is_some_and(|host| self.hosts.contains(&host))
    }

    fn allows_origin(&self, value: &str) -> bool {
        let Some((scheme, authority)) = value.split_once("://") else {
            return false; // inclui "null"
        };
        matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
            && !authority.contains(['/', '?', '#'])
            && self.allows_host_header(authority)
    }
}

/// Extrai o nome de `host[:porta]` / `[v6][:porta]`. `None` se malformado (userinfo, porta
/// não numérica, vários `:` sem colchetes…): o chamador trata como recusa.
fn authority_host(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.contains(['@', '/', '\\', ' ']) {
        return None;
    }
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let (inner, after) = rest.split_once(']')?;
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (inner, port)
    } else {
        match value.split_once(':') {
            None => (value, None),
            Some((host, port)) if !port.contains(':') => (host, Some(port)),
            Some(_) => return None, // v6 sem colchetes: ambíguo
        }
    };
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn forbidden(detail: &'static str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({"detail": detail}))).into_response()
}

async fn check_host_and_origin(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(guard) = &state.host_guard {
        let headers = request.headers();
        if let Some(host) = headers.get(header::HOST)
            && !host.to_str().is_ok_and(|h| guard.allows_host_header(h))
        {
            return forbidden("Host not allowed");
        }
        if let Some(origin) = headers.get(header::ORIGIN)
            && !origin.to_str().is_ok_and(|o| guard.allows_origin(o))
        {
            return forbidden("Origin not allowed");
        }
    }
    next.run(request).await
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
        // Por último = mais externa: Host/Origin são checados antes do token e do corpo.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            check_host_and_origin,
        ))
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

/// Comparação sem saída antecipada: o tempo depende só do **maior** dos dois tamanhos, não de
/// onde (ou se) os bytes divergem — nem de os tamanhos diferirem. Evita vazar o token por timing.
///
/// O comprimento do segredo em si não é protegido (o chamador já o conhece pelo próprio
/// ambiente; o ganho de escondê-lo é desprezível frente a um token longo e aleatório).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let len_diff = u8::from(a.len() != b.len());
    let mismatch = (0..a.len().max(b.len())).fold(len_diff, |acc, i| {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        acc | (x ^ y)
    });
    std::hint::black_box(mismatch) == 0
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

    /// Corretude da comparação (WEB-1): o que importa para o timing é não haver saída
    /// antecipada — o que não dá para provar por teste de relógio sem flakiness, então aqui
    /// só se fixa a semântica nos casos em que um `==` com early-exit ou um padding ingênuo erraria.
    #[test]
    fn constant_time_eq_semantics_on_edge_cases() {
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(!constant_time_eq(b"x", b""));
        // divergência só no 1º, só no último byte, ou só no tamanho
        assert!(!constant_time_eq(b"Xbcdefgh", b"abcdefgh"));
        assert!(!constant_time_eq(b"abcdefgX", b"abcdefgh"));
        assert!(!constant_time_eq(b"abcdefgh", b"abcdefghi"));
        // padding com NUL não pode igualar: "abc" != "abc\0"
        assert!(!constant_time_eq(b"abc", b"abc\0"));
        assert!(!constant_time_eq(b"abc\0", b"abc"));
        assert!(!constant_time_eq(b"\0", b""));
        // bytes não ASCII
        assert!(constant_time_eq("ação".as_bytes(), "ação".as_bytes()));
        assert!(!constant_time_eq("ação".as_bytes(), "acao".as_bytes()));
    }

    #[tokio::test]
    async fn token_comparison_rejects_prefixes_extensions_and_case_changes() {
        let (_d, app) = app(Some("s3cret"));
        for bad in ["s3cre", "s3crets", "S3CRET", "s3cret ", " s3cret", ""] {
            let (status, _) = send(&app, Method::GET, "/knowledge", None, Some(bad)).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{bad:?}");
        }
        // outros esquemas e cabeçalho malformado também são 401
        for header_value in ["Basic s3cret", "s3cret", "bearer s3cret", "Bearer"] {
            let req = axum::http::Request::builder()
                .uri("/knowledge")
                .header(header::AUTHORIZATION, header_value)
                .body(Body::empty())
                .unwrap();
            let status = app.clone().oneshot(req).await.unwrap().status();
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{header_value:?}");
        }
    }

    // ------------------------------------------------------------ bind (WEB-1 / R3)

    fn addr(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn loopback_may_bind_without_a_token() {
        for host in ["127.0.0.1", "127.1.2.3", "::1"] {
            assert_eq!(validate_bind(addr(host), None), Ok(()), "{host}");
        }
    }

    #[test]
    fn anything_else_requires_a_non_empty_token_fail_closed() {
        for host in [
            "0.0.0.0",
            "::",
            "192.168.1.10",
            "10.0.0.1",
            "8.8.8.8",
            "169.254.1.1",
            "fe80::1",
            // não reconhecido como loopback pelo std: tratado como externo (falha fechada)
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(
                validate_bind(addr(host), None),
                Err(BindError::TokenRequired(addr(host))),
                "{host} sem token"
            );
            assert_eq!(
                validate_bind(addr(host), Some("")),
                Err(BindError::TokenRequired(addr(host))),
                "{host} com token vazio"
            );
            assert_eq!(validate_bind(addr(host), Some("t0ken")), Ok(()), "{host}");
        }
        assert!(
            BindError::TokenRequired(addr("0.0.0.0"))
                .to_string()
                .contains("CHIEKO_WEB_TOKEN")
        );
    }

    #[tokio::test]
    async fn empty_token_in_state_is_treated_as_absent_not_as_blank_password() {
        // `Some("")` não pode virar "exige Bearer vazio": vira "sem token" (e o bind já recusou
        // antes, em `validate_bind`).
        let (_d, app) = app(Some(""));
        assert_eq!(
            send(&app, Method::GET, "/knowledge", None, None).await.0,
            StatusCode::OK
        );
    }

    // ------------------------------------------------------------ Host / Origin

    fn guarded(guard: Option<HostGuard>, token: Option<&str>) -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(&dir.path().join("v"), &dir.path().join("d.db")).unwrap();
        let state = AppState::new(Arc::new(vault), token.map(str::to_owned)).with_host_guard(guard);
        (dir, router(state))
    }

    async fn get_with(app: &Router, uri: &str, headers: &[(&str, &str)]) -> StatusCode {
        let mut req = axum::http::Request::builder().method(Method::GET).uri(uri);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        app.clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn host_guard_accepts_loopback_names_with_any_port_and_case() {
        let (_d, app) = guarded(Some(HostGuard::loopback()), None);
        for host in [
            "localhost",
            "localhost:8080",
            "LocalHost:1",
            "localhost.",
            "127.0.0.1",
            "127.0.0.1:8080",
            "[::1]",
            "[::1]:8080",
        ] {
            assert_eq!(
                get_with(&app, "/health", &[("host", host)]).await,
                StatusCode::OK,
                "{host}"
            );
        }
        // sem Host (HTTP/1.0, `oneshot`): aceito — um rebinding sempre envia Host.
        assert_eq!(get_with(&app, "/health", &[]).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn host_guard_blocks_rebinding_and_malformed_hosts() {
        let (_d, app) = guarded(Some(HostGuard::loopback()), None);
        for host in [
            "evil.example",
            "evil.example:8080",
            "localhost.evil.example",
            "evil-localhost",
            "127.0.0.1.evil.example",
            "localhost@evil.example",
            "evil.example@localhost",
            "localhost:80:80",
            "localhost:abc",
            "localhost:",
            "localhost:999999",
            "[::1]x",
            "[::2]",
            "::1",
            "0.0.0.0",
            "",
        ] {
            assert_eq!(
                get_with(&app, "/knowledge", &[("host", host)]).await,
                StatusCode::FORBIDDEN,
                "{host:?}"
            );
        }
    }

    #[tokio::test]
    async fn host_guard_checks_origin_when_present() {
        let (_d, app) = guarded(Some(HostGuard::loopback()), None);
        for origin in [
            "http://localhost:8080",
            "https://localhost",
            "http://127.0.0.1:3000",
            "http://[::1]:3000",
        ] {
            assert_eq!(
                get_with(
                    &app,
                    "/health",
                    &[("host", "localhost:8080"), ("origin", origin)]
                )
                .await,
                StatusCode::OK,
                "{origin}"
            );
        }
        for origin in [
            "null",
            "http://evil.example",
            "https://evil.example:8080",
            "http://localhost.evil.example",
            "ftp://localhost",
            "file://localhost",
            "http://localhost/path",
            "http://localhost?x",
            "localhost",
            "http://user@localhost",
            "",
        ] {
            assert_eq!(
                get_with(
                    &app,
                    "/health",
                    &[("host", "localhost:8080"), ("origin", origin)]
                )
                .await,
                StatusCode::FORBIDDEN,
                "{origin:?}"
            );
        }
        // sem Origin (curl, MCP, scripts): aceito
        assert_eq!(
            get_with(&app, "/health", &[("host", "localhost")]).await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn host_guard_runs_before_the_token_and_a_valid_token_does_not_bypass_it() {
        let (_d, app) = guarded(Some(HostGuard::loopback()), Some("s3cret"));
        // Host forjado sem token: 403 (não 401) — o rebinding nem chega à autenticação.
        assert_eq!(
            get_with(&app, "/knowledge", &[("host", "evil.example")]).await,
            StatusCode::FORBIDDEN
        );
        // Token correto + Host forjado: ainda 403.
        assert_eq!(
            get_with(
                &app,
                "/knowledge",
                &[("host", "evil.example"), ("authorization", "Bearer s3cret")]
            )
            .await,
            StatusCode::FORBIDDEN
        );
        // Host bom + token certo: 200; Host bom sem token: 401.
        assert_eq!(
            get_with(
                &app,
                "/knowledge",
                &[("host", "localhost"), ("authorization", "Bearer s3cret")]
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            get_with(&app, "/knowledge", &[("host", "localhost")]).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn host_guard_error_body_is_the_fastapi_detail_shape() {
        let (_d, app) = guarded(Some(HostGuard::loopback()), None);
        let req = axum::http::Request::builder()
            .uri("/health")
            .header("host", "evil.example")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body, json!({"detail": "Host not allowed"}));
    }

    #[tokio::test]
    async fn without_a_guard_every_host_is_accepted_as_before() {
        let (_d, app) = guarded(None, None);
        assert_eq!(
            get_with(
                &app,
                "/health",
                &[("host", "evil.example"), ("origin", "null")]
            )
            .await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn custom_allowlist_replaces_the_loopback_names() {
        let (_d, app) = guarded(Some(HostGuard::new(["Chieko.Example.", "[::1]"])), None);
        for (host, expected) in [
            ("chieko.example", StatusCode::OK),
            ("chieko.example:8443", StatusCode::OK),
            ("[::1]:80", StatusCode::OK),
            ("localhost", StatusCode::FORBIDDEN),
            ("other.example", StatusCode::FORBIDDEN),
        ] {
            assert_eq!(
                get_with(&app, "/health", &[("host", host)]).await,
                expected,
                "{host}"
            );
        }
    }

    #[test]
    fn from_config_defaults_follow_the_bind_address() {
        let loopback = addr("127.0.0.1");
        let open = addr("0.0.0.0");
        // padrão: guard em loopback; sem guard fora (lá o token é a fronteira)
        assert_eq!(
            HostGuard::from_config(None, loopback),
            Some(HostGuard::loopback())
        );
        assert_eq!(
            HostGuard::from_config(Some("  "), loopback),
            Some(HostGuard::loopback())
        );
        assert_eq!(HostGuard::from_config(None, open), None);
        // "*" desliga em qualquer bind
        assert_eq!(HostGuard::from_config(Some("*"), loopback), None);
        assert_eq!(HostGuard::from_config(Some(" * "), open), None);
        // lista explícita vale em qualquer bind e normaliza
        let listed = HostGuard::from_config(Some("A.com, b.com ,,"), open);
        assert_eq!(listed, Some(HostGuard::new(["a.com", "b.com"])));
        assert_eq!(
            HostGuard::from_config(Some("a.com"), loopback),
            Some(HostGuard::new(["a.com"]))
        );
    }

    #[test]
    fn authority_parser_edge_cases() {
        assert_eq!(
            authority_host("Example.COM:80").as_deref(),
            Some("example.com")
        );
        assert_eq!(authority_host("[::1]:80").as_deref(), Some("::1"));
        assert_eq!(
            authority_host("[2001:db8::1]").as_deref(),
            Some("2001:db8::1")
        );
        for bad in [
            "", " ", ":80", "[::1", "[::1]:", "[::1]:x", "a:b:c", "a b", "a/b", "a@b", "a:123456",
        ] {
            assert_eq!(authority_host(bad), None, "{bad:?}");
        }
    }
}
