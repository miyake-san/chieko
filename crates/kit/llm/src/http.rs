//! Transporte HTTP compartilhado pelos adapters: validação de endpoint, guarda SSRF, auth, limites,
//! erros e SSE.
//!
//! ## Guarda SSRF (ADR-013 / ADR-014 R6)
//!
//! - A faixa de IPs proibidos é a mesma do `kit-web-fetch` ([`kit_web_fetch::is_forbidden_ip`]):
//!   loopback, RFC 1918, link-local/metadata (`169.254.169.254`), CGNAT, ULA, IPv4 embutido em IPv6…
//! - Host literal (IP) é checado em [`validate_base_url`]; nome de domínio é checado **na resolução
//!   DNS** por um resolvedor próprio instalado no `reqwest` (DNS pinning: conecta exatamente aos
//!   endereços filtrados; não há segunda resolução).
//! - Loopback (`127.0.0.0/8`, `::1`, `localhost`) só com opt-in explícito
//!   ([`EndpointPolicy::allow_loopback`]); um domínio público que resolve para loopback continua
//!   bloqueado mesmo com o opt-in (rebinding).
//! - Rede privada só para hosts listados em [`EndpointPolicy::allow_private_hosts`].
//! - Proxies de ambiente são ignorados (`no_proxy`): um proxy resolveria o nome por nós e esconderia
//!   o IP real da guarda. Proxy corporativo, portanto, não é suportado (pendência declarada).
//! - Redirects nunca são seguidos.

use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use kit_web_fetch::is_forbidden_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER};
use reqwest::{Client, Response, redirect};
use serde_json::Value;
use url::{Host, Url};

use crate::error::ProviderError;
use crate::provider::LlmEventStream;
use crate::secret::{Secret, redact_text};
use crate::sse::{SseEvent, SseParser};
use crate::types::LlmEvent;

/// Como a chave é enviada.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AuthScheme {
    /// `Authorization: Bearer <chave>`.
    #[default]
    Bearer,
    /// Header próprio com a chave pura (ex.: `x-goog-api-key`, `x-api-key`).
    Header(String),
    /// Sem autenticação (servidores locais).
    None,
}

/// Quais endpoints são aceitos (ver a seção "Guarda SSRF" do módulo).
///
/// Padrão (fechado): só HTTPS, só hosts cujo IP é público, sem loopback.
#[derive(Debug, Clone, Default)]
pub struct EndpointPolicy {
    /// Hosts onde HTTP (sem TLS) é permitido além de loopback. Não libera IP privado por si só.
    pub allow_http_hosts: Vec<String>,
    /// Se `Some`, só estes hosts são aceitos.
    pub allowed_hosts: Option<Vec<String>>,
    /// Opt-in: aceita `base_url` em loopback (`127.0.0.0/8`, `::1`, `localhost`, `*.localhost`),
    /// com ou sem TLS. Servidores locais (Ollama, LM Studio, NIM local) e testes.
    pub allow_loopback: bool,
    /// Hosts (nome ou IP literal, comparação sem caixa) autorizados a usar qualquer endereço,
    /// inclusive rede privada/link-local (ex.: NIM self-hosted em `gpu.lan`). Opt-in explícito.
    pub allow_private_hosts: Vec<String>,
}

impl EndpointPolicy {
    /// Política padrão + loopback liberado (servidores locais e testes).
    pub fn loopback() -> Self {
        Self {
            allow_loopback: true,
            ..Self::default()
        }
    }
}

/// Quais IPs a resolução DNS do host da `base_url` pode devolver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Só IPs públicos (`!is_forbidden_ip`).
    Public,
    /// Só loopback (host `localhost` com opt-in).
    Loopback,
    /// Qualquer IP (host em `allow_private_hosts`).
    Any,
}

impl Reach {
    fn permits(self, ip: IpAddr) -> bool {
        match self {
            Self::Public => !is_forbidden_ip(ip),
            Self::Loopback => ip.to_canonical().is_loopback(),
            Self::Any => true,
        }
    }
}

/// Configuração HTTP de um adapter.
#[derive(Clone)]
pub struct HttpConfig {
    /// URL base (`https://api.openai.com/v1`), sem query nem credenciais.
    pub base_url: String,
    /// Chave de API.
    pub api_key: Option<Secret>,
    /// Forma de autenticação.
    pub auth: AuthScheme,
    /// Headers adicionais (ex.: `HTTP-Referer`, `X-Title`, `Api-Revision`). Valores nunca aparecem em `Debug`.
    pub extra_headers: Vec<(String, String)>,
    /// Timeout de conexão.
    pub connect_timeout: Duration,
    /// Timeout até os headers da resposta e para ler corpos não-stream.
    pub request_timeout: Duration,
    /// Silêncio máximo entre pedaços de um stream.
    pub idle_timeout: Duration,
    /// Teto de bytes de corpo não-stream.
    pub max_body_bytes: usize,
    /// Política de endpoints.
    pub policy: EndpointPolicy,
}

impl HttpConfig {
    /// Configuração com padrões (conexão 10 s, requisição 120 s, ocioso 60 s, corpo 8 MiB).
    pub fn new(base_url: impl Into<String>, api_key: Option<Secret>, auth: AuthScheme) -> Self {
        Self {
            base_url: base_url.into(),
            api_key,
            auth,
            extra_headers: Vec::new(),
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(120),
            idle_timeout: Duration::from_secs(60),
            max_body_bytes: 8 * 1024 * 1024,
            policy: EndpointPolicy::default(),
        }
    }
}

impl fmt::Debug for HttpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("auth", &self.auth)
            .field(
                "extra_header_names",
                &self
                    .extra_headers
                    .iter()
                    .map(|(k, _)| k.as_str())
                    .collect::<Vec<_>>(),
            )
            .field("request_timeout", &self.request_timeout)
            .finish_non_exhaustive()
    }
}

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        Host::Ipv4(ip) => IpAddr::V4(*ip).is_loopback(),
        Host::Ipv6(ip) => IpAddr::V6(*ip).to_canonical().is_loopback(),
    }
}

/// Valida uma URL base contra a política. Nunca ecoa a URL nos erros (pode ter credenciais coladas).
///
/// Hosts literais (IP) são julgados aqui; nomes de domínio são julgados de novo na resolução DNS.
pub fn validate_base_url(raw: &str, policy: &EndpointPolicy) -> Result<Url, ProviderError> {
    check_endpoint(raw, policy).map(|(url, _)| url)
}

pub(crate) fn check_endpoint(
    raw: &str,
    policy: &EndpointPolicy,
) -> Result<(Url, Reach), ProviderError> {
    let url = Url::parse(raw).map_err(|_| ProviderError::Config("base_url inválida".into()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ProviderError::Config(
            "base_url não pode conter credenciais".into(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProviderError::Config(
            "base_url não pode ter query nem fragmento".into(),
        ));
    }
    let host = url
        .host()
        .ok_or_else(|| ProviderError::Config("base_url sem host".into()))?;
    let host_str = url.host_str().unwrap_or_default().to_ascii_lowercase();
    // `url` devolve IPv6 entre colchetes em `host_str`; a lista pode ter as duas formas.
    let bare = host_str.trim_start_matches('[').trim_end_matches(']');
    let listed = |list: &[String]| {
        list.iter().any(|h| {
            let h = h.trim_start_matches('[').trim_end_matches(']');
            h.eq_ignore_ascii_case(bare)
        })
    };
    if let Some(allowed) = &policy.allowed_hosts
        && !listed(allowed)
    {
        return Err(ProviderError::Config("host fora da allowlist".into()));
    }
    let loopback = is_loopback(&host);
    let reach = if listed(&policy.allow_private_hosts) {
        Reach::Any
    } else if loopback {
        if !policy.allow_loopback {
            return Err(ProviderError::Blocked(
                "base_url em loopback exige opt-in (EndpointPolicy::allow_loopback)".into(),
            ));
        }
        Reach::Loopback
    } else {
        let literal = match host {
            Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
            Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
            Host::Domain(_) => None,
        };
        if literal.is_some_and(is_forbidden_ip) {
            return Err(ProviderError::Blocked(
                "base_url aponta para endereço privado/reservado; libere o host em \
                 EndpointPolicy::allow_private_hosts"
                    .into(),
            ));
        }
        Reach::Public
    };
    match url.scheme() {
        "https" => Ok((url, reach)),
        "http" if loopback || listed(&policy.allow_http_hosts) => Ok((url, reach)),
        "http" => Err(ProviderError::Config(
            "HTTP sem TLS só é permitido para loopback ou hosts liberados".into(),
        )),
        _ => Err(ProviderError::Config(
            "esquema de base_url não suportado".into(),
        )),
    }
}

/// Consulta DNS (ponto de injeção para testes de rebinding sem rede).
pub(crate) trait Lookup: Clone + Send + Sync + 'static {
    /// Todos os endereços de `host`.
    fn lookup(&self, host: String)
    -> impl Future<Output = std::io::Result<Vec<SocketAddr>>> + Send;
}

/// `getaddrinfo` do sistema via `tokio::net::lookup_host`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SystemLookup;

impl Lookup for SystemLookup {
    async fn lookup(&self, host: String) -> std::io::Result<Vec<SocketAddr>> {
        Ok(tokio::net::lookup_host((host.as_str(), 0)).await?.collect())
    }
}

/// Erro do resolvedor quando nenhum endereço é permitido (reconhecido por `downcast`).
#[derive(Debug)]
struct BlockedAddress(String);

impl fmt::Display for BlockedAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} resolve apenas para endereços não permitidos pela política",
            self.0
        )
    }
}

impl std::error::Error for BlockedAddress {}

/// Resolvedor que descarta IPs fora do [`Reach`] do host configurado (fail-closed).
#[derive(Debug, Clone)]
struct GuardedResolver<L> {
    lookup: L,
    reach: Reach,
}

impl<L: Lookup> Resolve for GuardedResolver<L> {
    fn resolve(&self, name: Name) -> Resolving {
        let lookup = self.lookup.clone();
        let reach = self.reach;
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let kept: Vec<SocketAddr> = lookup
                .lookup(host.clone())
                .await?
                .into_iter()
                .filter(|a| reach.permits(a.ip()))
                .collect();
            if kept.is_empty() {
                return Err(
                    Box::new(BlockedAddress(host)) as Box<dyn std::error::Error + Send + Sync>
                );
            }
            let addrs: Addrs = Box::new(kept.into_iter());
            Ok(addrs)
        })
    }
}

/// Mensagem do erro com a cadeia de causas; `Blocked` se a causa for a guarda SSRF.
fn classify_reqwest(e: &reqwest::Error) -> Result<String, String> {
    let mut text = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(cause) = source {
        if let Some(blocked) = cause.downcast_ref::<BlockedAddress>() {
            return Err(blocked.to_string());
        }
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    Ok(text)
}

fn header_pair(
    name: &str,
    value: &str,
    sensitive: bool,
) -> Result<(HeaderName, HeaderValue), ProviderError> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| ProviderError::Config("nome de header inválido".into()))?;
    let mut value = HeaderValue::from_str(value)
        .map_err(|_| ProviderError::Config(format!("valor inválido para o header {name}")))?;
    value.set_sensitive(sensitive);
    Ok((name, value))
}

/// Cliente HTTP configurado (sem redirects, headers prontos).
#[derive(Clone)]
pub(crate) struct Transport {
    client: Client,
    base: String,
    headers: HeaderMap,
    secrets: Vec<String>,
    request_timeout: Duration,
    idle_timeout: Duration,
    max_body_bytes: usize,
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transport")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

const ERROR_BODY_LIMIT: usize = 64 * 1024;
const MESSAGE_LIMIT: usize = 500;

impl Transport {
    pub(crate) fn new(config: &HttpConfig) -> Result<Self, ProviderError> {
        Self::with_lookup(config, SystemLookup)
    }

    /// Igual a [`Transport::new`], com a consulta DNS injetada (testes de rebinding).
    pub(crate) fn with_lookup<L: Lookup>(
        config: &HttpConfig,
        lookup: L,
    ) -> Result<Self, ProviderError> {
        let (url, reach) = check_endpoint(&config.base_url, &config.policy)?;
        let mut headers = HeaderMap::new();
        let mut secrets = Vec::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if let Some(key) = &config.api_key {
            secrets.push(key.expose().to_owned());
            match &config.auth {
                AuthScheme::Bearer => {
                    let (n, v) =
                        header_pair("authorization", &format!("Bearer {}", key.expose()), true)?;
                    headers.insert(n, v);
                }
                AuthScheme::Header(name) => {
                    let (n, v) = header_pair(name, key.expose(), true)?;
                    headers.insert(n, v);
                }
                AuthScheme::None => {}
            }
        }
        for (name, value) in &config.extra_headers {
            secrets.push(value.clone());
            let (n, v) = header_pair(name, value, true)?;
            headers.insert(n, v);
        }
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(config.connect_timeout)
            // Proxy resolveria o nome por nós e esconderia o IP real da guarda; também evita que
            // um proxy de sandbox intercepte loopback (HTTP 400 "Direct IP access is not allowed").
            .no_proxy()
            .dns_resolver(Arc::new(GuardedResolver { lookup, reach }))
            .build()
            .map_err(|e| ProviderError::Config(format!("cliente HTTP: {}", e.without_url())))?;
        Ok(Self {
            client,
            base: url.as_str().trim_end_matches('/').to_owned(),
            headers,
            secrets,
            request_timeout: config.request_timeout,
            idle_timeout: config.idle_timeout,
            max_body_bytes: config.max_body_bytes,
        })
    }

    fn secret_refs(&self) -> Vec<&str> {
        self.secrets.iter().map(String::as_str).collect()
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        redact_text(text, &self.secret_refs())
    }

    /// Header público (não-segredo, não redigido), inserido só se o chamador não definiu o mesmo nome
    /// em `extra_headers`. Ex.: `anthropic-version`.
    pub(crate) fn with_default_header(
        mut self,
        name: &str,
        value: &str,
    ) -> Result<Self, ProviderError> {
        let (n, v) = header_pair(name, value, false)?;
        if !self.headers.contains_key(&n) {
            self.headers.insert(n, v);
        }
        Ok(self)
    }

    fn map_error(&self, e: reqwest::Error) -> ProviderError {
        if e.is_timeout() {
            return ProviderError::Timeout("requisição".into());
        }
        match classify_reqwest(&e.without_url()) {
            Ok(text) => ProviderError::Transport(self.redact(&text)),
            Err(blocked) => ProviderError::Blocked(self.redact(&blocked)),
        }
    }

    /// `POST {base}{path}` com corpo JSON. 2xx → `Response`; demais → erro tipado.
    pub(crate) async fn post(&self, path: &str, body: &Value) -> Result<Response, ProviderError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|e| ProviderError::Protocol(format!("serializar corpo: {e}")))?;
        let request = self
            .client
            .post(format!("{}{}", self.base, path))
            .headers(self.headers.clone())
            .body(bytes);
        self.send(request).await
    }

    /// `GET {base}{path_and_query}` autenticado (mesmos headers de auth, sem `content-type`).
    ///
    /// Passa pela mesma guarda SSRF (resolvedor do cliente), sem redirects, com `request_timeout`
    /// até os headers; erros não-2xx são tipados e redigidos como no `POST`. O chamador monta a
    /// query já codificada (ver `models.rs`); a URL nunca entra nas mensagens de erro
    /// (`without_url`). Use [`Transport::read_json`] para ler o corpo com limite de bytes.
    pub(crate) async fn get(&self, path_and_query: &str) -> Result<Response, ProviderError> {
        let mut headers = self.headers.clone();
        headers.remove(CONTENT_TYPE);
        let request = self
            .client
            .get(format!("{}{}", self.base, path_and_query))
            .headers(headers);
        self.send(request).await
    }

    /// `GET` + leitura do corpo JSON com limite (`max_body_bytes`) e timeout.
    pub(crate) async fn get_json(&self, path_and_query: &str) -> Result<Value, ProviderError> {
        let response = self.get(path_and_query).await?;
        self.read_json(response).await.map(|(value, _)| value)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Response, ProviderError> {
        let response = tokio::time::timeout(self.request_timeout, request.send())
            .await
            .map_err(|_| ProviderError::Timeout("aguardando resposta".into()))?
            .map_err(|e| self.map_error(e))?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(self.error_from_response(response).await)
        }
    }

    async fn read_limited(
        &self,
        response: &mut Response,
        limit: usize,
        truncate: bool,
    ) -> Result<Vec<u8>, ProviderError> {
        let mut out = Vec::new();
        loop {
            let chunk = tokio::time::timeout(self.idle_timeout, response.chunk())
                .await
                .map_err(|_| ProviderError::Timeout("lendo corpo".into()))?
                .map_err(|e| self.map_error(e))?;
            let Some(chunk) = chunk else { return Ok(out) };
            if out.len() + chunk.len() > limit {
                if truncate {
                    out.extend_from_slice(&chunk[..limit.saturating_sub(out.len())]);
                    return Ok(out);
                }
                return Err(ProviderError::Protocol(
                    "corpo da resposta excede o limite".into(),
                ));
            }
            out.extend_from_slice(&chunk);
        }
    }

    /// Lê o corpo 2xx como JSON (com limite). Devolve também o id de requisição do provider.
    pub(crate) async fn read_json(
        &self,
        mut response: Response,
    ) -> Result<(Value, Option<String>), ProviderError> {
        let request_id = request_id(&response);
        // Falha cedo se o servidor já declara um corpo grande demais (e confere durante a leitura).
        if response
            .content_length()
            .is_some_and(|len| len > self.max_body_bytes as u64)
        {
            return Err(ProviderError::Protocol(
                "corpo da resposta excede o limite".into(),
            ));
        }
        let bytes = tokio::time::timeout(
            self.request_timeout,
            self.read_limited(&mut response, self.max_body_bytes, false),
        )
        .await
        .map_err(|_| ProviderError::Timeout("lendo corpo".into()))??;
        let value = serde_json::from_slice(&bytes)
            .map_err(|_| ProviderError::Protocol("corpo não é JSON válido".into()))?;
        Ok((value, request_id))
    }

    async fn error_from_response(&self, mut response: Response) -> ProviderError {
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let body = self
            .read_limited(&mut response, ERROR_BODY_LIMIT, true)
            .await
            .unwrap_or_default();
        let message = self.error_message(&body);
        match status {
            401 | 403 => ProviderError::Auth { status, message },
            429 => ProviderError::RateLimited {
                status,
                retry_after,
                message,
            },
            400..=499 => ProviderError::BadRequest { status, message },
            500..=599 => ProviderError::Server { status, message },
            _ => ProviderError::Protocol(format!("status HTTP inesperado {status}: {message}")),
        }
    }

    fn error_message(&self, body: &[u8]) -> String {
        let raw = serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| {
                let err = v.get("error").unwrap_or(&v);
                err.get("message")
                    .or(Some(err))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
        let redacted = self.redact(&raw);
        redacted.chars().take(MESSAGE_LIMIT).collect()
    }

    /// Transforma a resposta SSE em um [`LlmEventStream`] alimentado por uma task.
    pub(crate) fn spawn_sse<D: SseDecoder>(
        &self,
        mut response: Response,
        mut decoder: D,
    ) -> LlmEventStream {
        let (tx, stream) = LlmEventStream::channel(64);
        let this = self.clone();
        let task = tokio::spawn(async move {
            let mut parser = SseParser::new();
            loop {
                let chunk = match tokio::time::timeout(this.idle_timeout, response.chunk()).await {
                    Err(_) => {
                        let _ = tx
                            .send(Err(ProviderError::Timeout("stream ocioso".into())))
                            .await;
                        return;
                    }
                    Ok(Err(e)) => {
                        let _ = tx.send(Err(this.map_error(e))).await;
                        return;
                    }
                    Ok(Ok(chunk)) => chunk,
                };
                let Some(chunk) = chunk else { break };
                let events = match parser.feed(&chunk) {
                    Ok(events) => events,
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        return;
                    }
                };
                for event in events {
                    if !forward(&tx, decoder.on_event(&event)).await {
                        return;
                    }
                }
            }
            if let Some(event) = parser.finish()
                && !forward(&tx, decoder.on_event(&event)).await
            {
                return;
            }
            forward(&tx, decoder.on_end()).await;
        });
        stream.with_task(task)
    }
}

/// Envia eventos ao consumidor. `false` = parar (erro enviado ou consumidor largou o stream).
async fn forward(
    tx: &tokio::sync::mpsc::Sender<Result<LlmEvent, ProviderError>>,
    result: Result<Vec<LlmEvent>, ProviderError>,
) -> bool {
    match result {
        Ok(events) => {
            for event in events {
                if tx.send(Ok(event)).await.is_err() {
                    return false;
                }
            }
            true
        }
        Err(e) => {
            let _ = tx.send(Err(e)).await;
            false
        }
    }
}

fn request_id(response: &Response) -> Option<String> {
    ["x-request-id", "request-id", "x-goog-request-id"]
        .iter()
        .find_map(|h| response.headers().get(*h))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect())
}

/// Tradutor de eventos SSE de um provider para [`LlmEvent`].
pub(crate) trait SseDecoder: Send + 'static {
    /// Um evento SSE → zero ou mais eventos normalizados.
    fn on_event(&mut self, event: &SseEvent) -> Result<Vec<LlmEvent>, ProviderError>;
    /// Fim do corpo: emitir `Completed` pendente ou acusar truncamento.
    fn on_end(&mut self) -> Result<Vec<LlmEvent>, ProviderError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn endpoint_rules() {
        let p = EndpointPolicy::default();
        assert!(validate_base_url("https://api.openai.com/v1", &p).is_ok());
        assert!(validate_base_url("http://example.com/v1", &p).is_err());
        assert!(validate_base_url("ftp://example.com", &p).is_err());
        assert!(validate_base_url("https://user:pw@example.com", &p).is_err());
        assert!(validate_base_url("https://example.com/v1?key=abc", &p).is_err());
        let open = EndpointPolicy {
            allow_http_hosts: vec!["gpu.lan".into()],
            ..EndpointPolicy::default()
        };
        assert!(validate_base_url("http://gpu.lan:8000/v1", &open).is_ok());
        let strict = EndpointPolicy {
            allowed_hosts: Some(vec!["api.x.ai".into()]),
            ..EndpointPolicy::default()
        };
        assert!(validate_base_url("https://api.openai.com/v1", &strict).is_err());
        assert!(validate_base_url("https://api.x.ai/v1", &strict).is_ok());
    }

    #[test]
    fn loopback_requires_explicit_opt_in() {
        let closed = EndpointPolicy::default();
        let local = EndpointPolicy::loopback();
        for url in [
            "http://127.0.0.1:8080/v1",
            "http://127.9.9.9/v1",
            "http://localhost:1234/v1",
            "http://LOCALHOST./v1",
            "http://api.localhost/v1",
            "http://[::1]:1/v1",
            "https://[::ffff:127.0.0.1]/v1",
        ] {
            assert!(
                matches!(
                    validate_base_url(url, &closed),
                    Err(ProviderError::Blocked(_))
                ),
                "{url} deveria exigir opt-in"
            );
            assert!(validate_base_url(url, &local).is_ok(), "{url} com opt-in");
        }
    }

    #[test]
    fn private_link_local_and_metadata_literals_are_blocked_even_with_loopback_opt_in() {
        let local = EndpointPolicy {
            allow_http_hosts: vec!["10.0.0.5".into(), "169.254.169.254".into()],
            ..EndpointPolicy::loopback()
        };
        for url in [
            "https://10.0.0.5/v1",
            "http://10.0.0.5/v1",
            "https://192.168.1.10/v1",
            "https://172.16.0.1/v1",
            "http://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/v1",
            "https://[fd00::1]/v1",
            "https://[fe80::1]/v1",
            "https://[::ffff:10.0.0.5]/v1",
            "https://0.0.0.0/v1",
            "https://2130706433/v1", // 127.0.0.1 em decimal é loopback: passa só por opt-in
        ] {
            let r = validate_base_url(url, &local);
            if url.contains("2130706433") {
                assert!(r.is_ok(), "{url} = 127.0.0.1 com opt-in de loopback");
                assert!(matches!(
                    validate_base_url(url, &EndpointPolicy::default()),
                    Err(ProviderError::Blocked(_))
                ));
            } else {
                assert!(
                    matches!(r, Err(ProviderError::Blocked(_))),
                    "{url} deveria ser bloqueado: {r:?}"
                );
            }
        }
        let lan = EndpointPolicy {
            allow_private_hosts: vec!["10.0.0.5".into(), "[fd00::1]".into()],
            allow_http_hosts: vec!["10.0.0.5".into()],
            ..EndpointPolicy::default()
        };
        assert!(validate_base_url("http://10.0.0.5:8000/v1", &lan).is_ok());
        assert!(validate_base_url("https://[fd00::1]/v1", &lan).is_ok());
        assert!(validate_base_url("https://10.0.0.6/v1", &lan).is_err());
    }

    #[test]
    fn reach_filters_addresses() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(Reach::Public.permits(ip("8.8.8.8")));
        for s in ["127.0.0.1", "10.1.1.1", "169.254.169.254", "::1", "fd00::1"] {
            assert!(!Reach::Public.permits(ip(s)), "{s}");
        }
        assert!(Reach::Loopback.permits(ip("127.0.0.1")));
        assert!(Reach::Loopback.permits(ip("::ffff:127.0.0.1")));
        assert!(!Reach::Loopback.permits(ip("10.0.0.1")));
        assert!(!Reach::Loopback.permits(ip("8.8.8.8")));
        assert!(Reach::Any.permits(ip("10.0.0.1")));
    }

    /// DNS falso: todo nome resolve para `addr`, e conta as consultas.
    #[derive(Clone)]
    struct FakeDns {
        addr: IpAddr,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Lookup for FakeDns {
        fn lookup(
            &self,
            host: String,
        ) -> impl Future<Output = std::io::Result<Vec<SocketAddr>>> + Send {
            self.calls.lock().unwrap().push(host);
            let addr = self.addr;
            async move { Ok(vec![SocketAddr::new(addr, 0)]) }
        }
    }

    /// Servidor HTTP mínimo em `127.0.0.1` que responde `{}` uma vez por conexão.
    async fn tiny_server() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let _ = sock.read(&mut buf).await;
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")
                        .await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        port
    }

    fn fake(addr: &str) -> (FakeDns, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (
            FakeDns {
                addr: addr.parse().unwrap(),
                calls: Arc::clone(&calls),
            },
            calls,
        )
    }

    #[tokio::test]
    async fn literal_loopback_with_opt_in_reaches_local_server() {
        let port = tiny_server().await;
        let mut cfg = HttpConfig::new(format!("http://127.0.0.1:{port}"), None, AuthScheme::None);
        cfg.policy = EndpointPolicy::loopback();
        let t = Transport::new(&cfg).unwrap();
        let resp = t.post("/x", &serde_json::json!({})).await.unwrap();
        let (v, _) = t.read_json(resp).await.unwrap();
        assert_eq!(v, serde_json::json!({}));
    }

    #[tokio::test]
    async fn public_name_resolving_to_private_or_metadata_is_blocked_at_dns() {
        for target in ["10.0.0.7", "169.254.169.254", "127.0.0.1", "::1", "fd00::5"] {
            let (dns, calls) = fake(target);
            let mut cfg = HttpConfig::new("http://llm.example:9/v1", None, AuthScheme::None);
            // HTTP liberado para o host, loopback liberado: ainda assim o IP resolvido é barrado.
            cfg.policy = EndpointPolicy {
                allow_http_hosts: vec!["llm.example".into()],
                ..EndpointPolicy::loopback()
            };
            let t = Transport::with_lookup(&cfg, dns).unwrap();
            let err = t.post("/chat", &serde_json::json!({})).await.unwrap_err();
            assert!(
                matches!(&err, ProviderError::Blocked(m) if m.contains("llm.example")),
                "{target}: {err:?}"
            );
            assert!(!err.is_retryable());
            assert_eq!(calls.lock().unwrap().as_slice(), ["llm.example"]);
        }
    }

    #[tokio::test]
    async fn localhost_name_with_opt_in_only_accepts_loopback_addresses() {
        let port = tiny_server().await;
        let mut cfg = HttpConfig::new(format!("http://localhost:{port}"), None, AuthScheme::None);
        cfg.policy = EndpointPolicy::loopback();
        // `localhost` "envenenado" apontando para rede privada: bloqueado.
        let (dns, _) = fake("10.0.0.7");
        let t = Transport::with_lookup(&cfg, dns).unwrap();
        assert!(matches!(
            t.post("/x", &serde_json::json!({})).await,
            Err(ProviderError::Blocked(_))
        ));
        // `localhost` → 127.0.0.1: conecta no servidor local.
        let (dns, _) = fake("127.0.0.1");
        let t = Transport::with_lookup(&cfg, dns).unwrap();
        assert!(t.post("/x", &serde_json::json!({})).await.is_ok());
    }

    #[tokio::test]
    async fn private_host_opt_in_allows_any_address() {
        let port = tiny_server().await;
        let mut cfg = HttpConfig::new(format!("http://gpu.lan:{port}"), None, AuthScheme::None);
        cfg.policy = EndpointPolicy {
            allow_http_hosts: vec!["gpu.lan".into()],
            allow_private_hosts: vec!["gpu.lan".into()],
            ..EndpointPolicy::default()
        };
        // o servidor de teste está em loopback; "rede privada liberada" o alcança
        let (dns, _) = fake("127.0.0.1");
        let t = Transport::with_lookup(&cfg, dns).unwrap();
        assert!(t.post("/x", &serde_json::json!({})).await.is_ok());
    }

    /// `SystemLookup` real (getaddrinfo do sistema), sem `FakeDns`: `localhost` só devolve loopback.
    #[tokio::test]
    async fn system_lookup_resolves_localhost_to_loopback_only() {
        let addrs = SystemLookup.lookup("localhost".into()).await.unwrap();
        assert!(!addrs.is_empty(), "localhost sem endereços");
        assert!(
            addrs.iter().all(|a| a.ip().to_canonical().is_loopback()),
            "localhost do sistema devolveu endereço não-loopback: {addrs:?}"
        );
        // Todos passam no `Reach::Loopback` e nenhum passa no `Reach::Public`.
        assert!(addrs.iter().all(|a| Reach::Loopback.permits(a.ip())));
        assert!(addrs.iter().all(|a| !Reach::Public.permits(a.ip())));
    }

    /// Caminho completo com o resolvedor real: `Transport::new` (= `SystemLookup`) + GET autenticado.
    #[tokio::test]
    async fn system_lookup_get_to_localhost_with_opt_in_reaches_local_server() {
        let port = tiny_server().await;
        let mut cfg = HttpConfig::new(format!("http://localhost:{port}"), None, AuthScheme::None);
        cfg.policy = EndpointPolicy::loopback();
        let t = Transport::new(&cfg).unwrap();
        assert_eq!(t.get_json("/models").await.unwrap(), serde_json::json!({}));
        // Sem opt-in o mesmo endpoint é recusado antes de qualquer resolução.
        cfg.policy = EndpointPolicy::default();
        assert!(matches!(
            Transport::new(&cfg),
            Err(ProviderError::Blocked(_))
        ));
    }

    #[tokio::test]
    async fn get_is_blocked_at_dns_like_post() {
        let (dns, calls) = fake("169.254.169.254");
        let mut cfg = HttpConfig::new("https://llm.example/v1", None, AuthScheme::None);
        cfg.policy = EndpointPolicy::loopback();
        let t = Transport::with_lookup(&cfg, dns).unwrap();
        let err = t.get("/models?pageSize=10").await.unwrap_err();
        assert!(matches!(err, ProviderError::Blocked(_)), "{err:?}");
        assert!(!err.to_string().contains("pageSize"), "URL vazou: {err}");
        assert_eq!(calls.lock().unwrap().as_slice(), ["llm.example"]);
    }

    #[test]
    fn default_header_does_not_override_caller_header_and_is_not_redacted() {
        let mut cfg = HttpConfig::new("https://a.example/v1", None, AuthScheme::None);
        cfg.extra_headers
            .push(("anthropic-version".into(), "2099-01-01".into()));
        let t = Transport::new(&cfg)
            .unwrap()
            .with_default_header("anthropic-version", "2026-10-21")
            .unwrap()
            .with_default_header("x-extra", "v")
            .unwrap();
        assert_eq!(t.headers["anthropic-version"], "2099-01-01");
        assert_eq!(t.headers["x-extra"], "v");
        assert!(!t.headers["x-extra"].is_sensitive());
    }

    #[test]
    fn config_error_does_not_echo_credentials_and_debug_is_redacted() {
        let err = validate_base_url(
            "https://user:hunter2@example.com",
            &EndpointPolicy::default(),
        )
        .unwrap_err();
        assert!(!err.to_string().contains("hunter2"));
        let mut cfg = HttpConfig::new(
            "https://a.b/v1",
            Some(Secret::new("sk-topsecretvalue1234")),
            AuthScheme::Bearer,
        );
        cfg.extra_headers
            .push(("X-Custom".into(), "valor-secreto-xyz".into()));
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("topsecret") && !dbg.contains("valor-secreto"));
        assert!(dbg.contains("x-custom") || dbg.contains("X-Custom"));
        let t = Transport::new(&cfg).unwrap();
        let dbg = format!("{t:?}");
        assert!(!dbg.contains("topsecret"));
        assert!(
            !t.redact("falhou com sk-topsecretvalue1234 e valor-secreto-xyz")
                .contains("secret")
        );
    }
}
