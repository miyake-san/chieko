//! Cliente HTTP com as defesas de RE-7 (SSRF), RE-8 (tamanho), RE-9 (timeouts) e RE-10 (MIME).

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use reqwest::{
    Client,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use url::Url;

use crate::{
    FetchError,
    extract::{Extracted, extract_html},
    guard::{is_forbidden_ip, validate_url},
};

/// Parâmetros do fetch. Os padrões são **fail-closed**.
#[derive(Debug, Clone)]
pub struct FetchPolicy {
    /// Permite loopback/redes privadas (uso local deliberado, ex.: `CHIEKO_ALLOW_PRIVATE_HOSTS=1`).
    pub allow_private_hosts: bool,
    /// Teto do corpo, em bytes (lido em streaming; acima disso → [`FetchError::TooLarge`]).
    pub max_bytes: usize,
    /// Máximo de redirects seguidos.
    pub max_redirects: usize,
    /// Timeout de conexão.
    pub connect_timeout: Duration,
    /// Timeout total da requisição.
    pub timeout: Duration,
    /// Valor de `User-Agent`.
    pub user_agent: String,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            allow_private_hosts: false,
            max_bytes: 5 * 1024 * 1024,
            max_redirects: 5,
            connect_timeout: Duration::from_secs(10),
            timeout: Duration::from_secs(30),
            user_agent: concat!("kit-web-fetch/", env!("CARGO_PKG_VERSION")).to_owned(),
        }
    }
}

/// Tipo de conteúdo reconhecido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    /// `text/html` ou `application/xhtml+xml`.
    Html,
    /// Outro texto (`text/*`, JSON, XML).
    Text,
}

/// Resposta já limitada e decodificada.
#[derive(Debug, Clone)]
pub struct Fetched {
    /// URL final (após redirects).
    pub url: Url,
    /// Tipo reconhecido.
    pub kind: ContentKind,
    /// Corpo decodificado como UTF-8 (com substituição de bytes inválidos).
    pub body: String,
}

impl Fetched {
    /// Extrai título/autor/texto se for HTML; para texto puro devolve o corpo e um título derivado
    /// do último segmento do caminho (ou da própria URL), como o coletor Python.
    #[must_use]
    pub fn extract(&self) -> Extracted {
        match self.kind {
            ContentKind::Html => extract_html(&self.body, &self.url),
            ContentKind::Text => Extracted {
                title: self
                    .url
                    .path_segments()
                    .and_then(|mut segments| segments.next_back())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| self.url.to_string(), str::to_owned),
                author: None,
                text: self.body.clone(),
            },
        }
    }
}

/// Porta de fetch: permite trocar o cliente HTTP por um falso nos testes dos consumidores.
pub trait Fetcher {
    /// Busca `url` respeitando a política do implementador.
    fn fetch(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send;
}

/// Implementação baseada em `reqwest`.
#[derive(Debug, Clone)]
pub struct HttpFetcher {
    client: Client,
    policy: FetchPolicy,
}

impl HttpFetcher {
    /// Constrói o cliente.
    ///
    /// Notas de segurança: proxies de ambiente são **desligados** (um proxy esconderia o IP real
    /// de destino da checagem) e a resolução DNS é filtrada por [`GuardedResolver`], o que também
    /// cobre redirects para nomes que resolvem para IPs internos (DNS rebinding simples).
    ///
    /// # Errors
    ///
    /// [`FetchError::Http`] se o cliente não puder ser construído.
    pub fn new(policy: FetchPolicy) -> Result<Self, FetchError> {
        let resolver = GuardedResolver::system(policy.allow_private_hosts);
        Self::with_resolver(policy, resolver)
    }

    /// Mesmo que [`HttpFetcher::new`], com o resolvedor injetado (testes de rebinding).
    pub(crate) fn with_resolver<L: Lookup>(
        policy: FetchPolicy,
        resolver: GuardedResolver<L>,
    ) -> Result<Self, FetchError> {
        let allow_private = policy.allow_private_hosts;
        let max_redirects = policy.max_redirects;
        let redirect = Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects {
                return attempt.error(format!("mais de {max_redirects} redirects"));
            }
            match validate_url(attempt.url(), allow_private) {
                Ok(()) => attempt.follow(),
                Err(err) => attempt.error(err.to_string()),
            }
        });
        let client = Client::builder()
            .user_agent(policy.user_agent.clone())
            .connect_timeout(policy.connect_timeout)
            .timeout(policy.timeout)
            .redirect(redirect)
            .no_proxy()
            .dns_resolver(Arc::new(resolver))
            .build()
            .map_err(|e| FetchError::Http(e.to_string()))?;
        Ok(Self { client, policy })
    }

    async fn fetch_inner(&self, raw: &str) -> Result<Fetched, FetchError> {
        let url = Url::parse(raw).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
        validate_url(&url, self.policy.allow_private_hosts)?;

        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| FetchError::Http(describe(&e)))?;
        if !response.status().is_success() {
            return Err(FetchError::Status(response.status().as_u16()));
        }
        let kind = classify(response.headers().get(reqwest::header::CONTENT_TYPE))?;
        let limit = self.policy.max_bytes;

        // Falha cedo se o servidor já declara um corpo grande demais...
        if response
            .content_length()
            .is_some_and(|len| len > limit as u64)
        {
            return Err(FetchError::TooLarge { limit });
        }
        // ...e confere durante o streaming (servidores podem mentir ou omitir o tamanho).
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| FetchError::Http(describe(&e)))?
        {
            if body.len() + chunk.len() > limit {
                return Err(FetchError::TooLarge { limit });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched {
            url: response.url().clone(),
            kind,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
        self.fetch_inner(url)
    }
}

/// Inclui a cadeia de causas: o motivo de um redirect bloqueado fica no `source`.
fn describe(err: &reqwest::Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Aceita só texto; rejeita binário (RE-10). Sem `Content-Type`, assume texto.
fn classify(header: Option<&reqwest::header::HeaderValue>) -> Result<ContentKind, FetchError> {
    let Some(value) = header else {
        return Ok(ContentKind::Text);
    };
    let raw = value.to_str().unwrap_or_default();
    let mime = raw
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "text/html" | "application/xhtml+xml" => Ok(ContentKind::Html),
        m if m.starts_with("text/")
            || m == "application/json"
            || m == "application/xml"
            || m.ends_with("+json")
            || m.ends_with("+xml") =>
        {
            Ok(ContentKind::Text)
        }
        _ => Err(FetchError::UnsupportedContentType(mime)),
    }
}

/// Consulta DNS usada pelo [`GuardedResolver`]. Existe como ponto de injeção para os testes
/// simularem DNS rebinding sem rede; em produção é sempre [`SystemLookup`].
pub(crate) trait Lookup: Clone + Send + Sync + 'static {
    /// Todos os endereços de `host` (porta irrelevante: o `reqwest` usa a da URL).
    fn lookup(
        &self,
        host: &str,
    ) -> impl std::future::Future<Output = std::io::Result<Vec<SocketAddr>>> + Send;
}

/// Resolução do sistema (`getaddrinfo` via `tokio::net::lookup_host`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SystemLookup;

impl Lookup for SystemLookup {
    fn lookup(
        &self,
        host: &str,
    ) -> impl std::future::Future<Output = std::io::Result<Vec<SocketAddr>>> + Send {
        let host = host.to_owned();
        async move { Ok(tokio::net::lookup_host((host.as_str(), 0)).await?.collect()) }
    }
}

/// Resolvedor DNS que descarta IPs internos. É aqui que se conhece o IP real do destino.
///
/// **DNS pinning.** O `reqwest` conecta *exatamente* aos endereços devolvidos por [`Resolve`]:
/// não há uma segunda resolução entre a checagem e o `connect`, então um servidor DNS malicioso
/// não consegue responder "público" para a checagem e "interno" para a conexão (rebinding
/// clássico). Cada conexão nova (inclusive cada salto de redirect) passa por aqui de novo e é
/// filtrada de novo; nada é cacheado entre chamadas.
#[derive(Debug, Clone)]
pub(crate) struct GuardedResolver<L> {
    lookup: L,
    forbidden: fn(IpAddr) -> bool,
}

impl GuardedResolver<SystemLookup> {
    pub(crate) fn system(allow_private: bool) -> Self {
        Self::new(SystemLookup, allow_private)
    }
}

impl<L: Lookup> GuardedResolver<L> {
    pub(crate) fn new(lookup: L, allow_private: bool) -> Self {
        let forbidden: fn(IpAddr) -> bool = if allow_private {
            |_| false
        } else {
            is_forbidden_ip
        };
        Self { lookup, forbidden }
    }

    /// Só para testes: substitui o predicado (ex.: aceitar o loopback do servidor de teste mas
    /// continuar barrando o resto, sem desligar a validação de redirects).
    #[cfg(test)]
    pub(crate) fn with_predicate(lookup: L, forbidden: fn(IpAddr) -> bool) -> Self {
        Self { lookup, forbidden }
    }
}

/// Mantém só os endereços permitidos; vazio → erro (fail-closed, nunca cai para "qualquer um").
pub(crate) fn filter_allowed(
    host: &str,
    resolved: Vec<SocketAddr>,
    forbidden: fn(IpAddr) -> bool,
) -> Result<Vec<SocketAddr>, String> {
    let kept: Vec<SocketAddr> = resolved
        .into_iter()
        .filter(|addr| !forbidden(addr.ip()))
        .collect();
    if kept.is_empty() {
        Err(format!(
            "{host} resolve apenas para endereços não permitidos"
        ))
    } else {
        Ok(kept)
    }
}

impl<L: Lookup> Resolve for GuardedResolver<L> {
    fn resolve(&self, name: Name) -> Resolving {
        let lookup = self.lookup.clone();
        let forbidden = self.forbidden;
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let resolved = lookup.lookup(&host).await?;
            let kept = filter_allowed(&host, resolved, forbidden)
                .map_err(|msg| -> Box<dyn std::error::Error + Send + Sync> { msg.into() })?;
            let addrs: Addrs = Box::new(kept.into_iter());
            Ok(addrs)
        })
    }
}
