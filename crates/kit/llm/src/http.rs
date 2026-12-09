//! Transporte HTTP compartilhado pelos adapters: validação de endpoint, auth, limites, erros e SSE.

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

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

/// Quais endpoints são aceitos.
///
/// HTTPS é sempre aceito; HTTP só para loopback ou hosts listados. Isto NÃO substitui a proteção SSRF
/// por DNS/IP privado da ADR-013 (pendente): hosts HTTPS que resolvem para rede privada passam.
#[derive(Debug, Clone, Default)]
pub struct EndpointPolicy {
    /// Hosts onde HTTP (sem TLS) é permitido além de loopback.
    pub allow_http_hosts: Vec<String>,
    /// Se `Some`, só estes hosts são aceitos.
    pub allowed_hosts: Option<Vec<String>>,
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
            d.eq_ignore_ascii_case("localhost") || d.to_ascii_lowercase().ends_with(".localhost")
        }
        Host::Ipv4(ip) => IpAddr::V4(*ip).is_loopback(),
        Host::Ipv6(ip) => IpAddr::V6(*ip).is_loopback(),
    }
}

/// Valida uma URL base contra a política. Nunca ecoa a URL nos erros (pode ter credenciais coladas).
pub fn validate_base_url(raw: &str, policy: &EndpointPolicy) -> Result<Url, ProviderError> {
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
    if let Some(allowed) = &policy.allowed_hosts
        && !allowed.iter().any(|h| h.eq_ignore_ascii_case(&host_str))
    {
        return Err(ProviderError::Config("host fora da allowlist".into()));
    }
    match url.scheme() {
        "https" => Ok(url),
        "http"
            if is_loopback(&host)
                || policy
                    .allow_http_hosts
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case(&host_str)) =>
        {
            Ok(url)
        }
        "http" => Err(ProviderError::Config(
            "HTTP sem TLS só é permitido para loopback ou hosts liberados".into(),
        )),
        _ => Err(ProviderError::Config(
            "esquema de base_url não suportado".into(),
        )),
    }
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
        let url = validate_base_url(&config.base_url, &config.policy)?;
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

    fn map_error(&self, e: reqwest::Error) -> ProviderError {
        if e.is_timeout() {
            ProviderError::Timeout("requisição".into())
        } else {
            ProviderError::Transport(self.redact(&e.without_url().to_string()))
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

    #[test]
    fn endpoint_rules() {
        let p = EndpointPolicy::default();
        assert!(validate_base_url("https://api.openai.com/v1", &p).is_ok());
        assert!(validate_base_url("http://127.0.0.1:8080/v1", &p).is_ok());
        assert!(validate_base_url("http://localhost:1234/v1", &p).is_ok());
        assert!(validate_base_url("http://[::1]:1/v1", &p).is_ok());
        assert!(validate_base_url("http://example.com/v1", &p).is_err());
        assert!(validate_base_url("ftp://example.com", &p).is_err());
        assert!(validate_base_url("https://user:pw@example.com", &p).is_err());
        assert!(validate_base_url("https://example.com/v1?key=abc", &p).is_err());
        let open = EndpointPolicy {
            allow_http_hosts: vec!["gpu.lan".into()],
            allowed_hosts: None,
        };
        assert!(validate_base_url("http://gpu.lan:8000/v1", &open).is_ok());
        let strict = EndpointPolicy {
            allow_http_hosts: vec![],
            allowed_hosts: Some(vec!["api.x.ai".into()]),
        };
        assert!(validate_base_url("https://api.openai.com/v1", &strict).is_err());
        assert!(validate_base_url("https://api.x.ai/v1", &strict).is_ok());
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
