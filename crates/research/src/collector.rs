//! Coleta de fontes (porta de `collector.py`) sobre a porta [`Fetcher`].
//!
//! As defesas de SSRF, teto de bytes e MIME (RE-7/8/10) vivem em `kit-web-fetch`; aqui só se
//! converte a resposta em [`Source`].

use chieko_core::Source;
use chrono::{DateTime, Utc};
use kit_web_fetch::{ContentKind, FetchError, Fetcher};
use url::Url;

/// `host[:porta]`, como o `netloc` do Python (sem credenciais, que o fetch já recusa).
fn domain_of(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => String::new(),
    }
}

/// Converte páginas em fontes.
#[derive(Debug, Clone)]
pub struct SourceCollector<F> {
    fetcher: F,
}

impl<F> SourceCollector<F> {
    /// Usa `fetcher` (real ou falso, nos testes).
    #[must_use]
    pub fn new(fetcher: F) -> Self {
        Self { fetcher }
    }

    /// Fonte digitada à mão (`source_type` padrão `manual`).
    #[must_use]
    pub fn create_manual_source(
        title: impl Into<String>,
        content: impl Into<String>,
        url: Option<String>,
        author: Option<String>,
        source_type: Option<String>,
        now: DateTime<Utc>,
    ) -> Source {
        let mut source = Source::new(title);
        source.url = url;
        source.author = author;
        source.raw_content = Some(content.into());
        source.source_type = source_type.unwrap_or_else(|| "manual".to_owned());
        source.accessed_at = now;
        source
    }
}

impl<F: Fetcher + Sync> SourceCollector<F> {
    /// Busca `url` e devolve a [`Source`]. `now` vira `accessed_at`.
    ///
    /// HTML → `source_type = "web"`, título/autor/texto extraídos, `metadata.domain`.
    /// Outro texto → `"document"`, título = último segmento do caminho (ou a URL).
    ///
    /// # Errors
    ///
    /// [`FetchError`] (bloqueio SSRF, HTTP não-2xx, corpo grande demais, MIME binário…).
    pub async fn fetch_url(&self, url: &str, now: DateTime<Utc>) -> Result<Source, FetchError> {
        let page = self.fetcher.fetch(url).await?;
        let parsed = Url::parse(url).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
        let mut source = Source::new(String::new());
        source.url = Some(url.to_owned());
        source.accessed_at = now;

        match page.kind {
            ContentKind::Html => {
                let extracted = page.extract();
                source.title = extracted.title;
                source.author = extracted.author;
                source.raw_content = Some(extracted.text);
                source.source_type = "web".to_owned();
                source
                    .metadata
                    .insert("domain".to_owned(), domain_of(&parsed).into());
            }
            ContentKind::Text => {
                source.title = parsed
                    .path_segments()
                    .and_then(|mut segments| segments.next_back())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| url.to_owned(), str::to_owned);
                source.raw_content = Some(page.body);
                source.source_type = "document".to_owned();
            }
        }
        Ok(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use kit_web_fetch::Fetched;

    /// Fetcher falso: devolve uma página fixa, sem rede.
    struct Canned(ContentKind, &'static str);

    impl Fetcher for Canned {
        fn fetch(
            &self,
            url: &str,
        ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
            let result = Url::parse(url)
                .map(|url| Fetched {
                    url,
                    kind: self.0,
                    body: self.1.to_owned(),
                })
                .map_err(|e| FetchError::InvalidUrl(e.to_string()));
            async move { result }
        }
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2025, 1, 2, 3, 4, 5).unwrap()
    }

    #[tokio::test]
    async fn html_becomes_a_web_source() {
        let html = r#"<title>Olá</title><meta name="author" content="Ada"><main>Texto <nav>x</nav>útil</main>"#;
        let collector = SourceCollector::new(Canned(ContentKind::Html, html));
        let s = collector
            .fetch_url("https://exemplo.org:8443/a/b", now())
            .await
            .unwrap();
        assert_eq!(
            (s.title.as_str(), s.author.as_deref()),
            ("Olá", Some("Ada"))
        );
        assert_eq!(s.raw_content.as_deref(), Some("Texto\nútil"));
        assert_eq!(s.source_type, "web");
        assert_eq!(s.url.as_deref(), Some("https://exemplo.org:8443/a/b"));
        assert_eq!(s.metadata["domain"], "exemplo.org:8443");
        assert_eq!(s.accessed_at, now());
    }

    #[tokio::test]
    async fn plain_text_becomes_a_document_titled_by_last_segment() {
        let collector = SourceCollector::new(Canned(ContentKind::Text, "{\"a\":1}"));
        let s = collector
            .fetch_url("https://api.exemplo.org/v1/data.json", now())
            .await
            .unwrap();
        assert_eq!(
            (s.title.as_str(), s.source_type.as_str()),
            ("data.json", "document")
        );
        assert_eq!(s.raw_content.as_deref(), Some("{\"a\":1}"));
        assert!(s.metadata.is_empty());

        let root = collector
            .fetch_url("https://api.exemplo.org/", now())
            .await
            .unwrap();
        assert_eq!(
            root.title, "https://api.exemplo.org/",
            "sem segmento → a própria URL"
        );
    }

    #[tokio::test]
    async fn fetch_errors_propagate() {
        let collector = SourceCollector::new(Canned(ContentKind::Text, ""));
        assert!(matches!(
            collector.fetch_url("não é url", now()).await,
            Err(FetchError::InvalidUrl(_))
        ));
    }

    #[test]
    fn manual_source_defaults() {
        let s =
            SourceCollector::<Canned>::create_manual_source("T", "corpo", None, None, None, now());
        assert_eq!(
            (s.source_type.as_str(), s.raw_content.as_deref()),
            ("manual", Some("corpo"))
        );
        assert_eq!(s.accessed_at, now());
    }
}
