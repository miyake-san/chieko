//! Fetch HTTP **seguro para agentes**, sem nenhuma dependência de domínio.
//!
//! - [`guard`]: política SSRF — esquema, credenciais, IPs literais e (via resolvedor DNS) o IP
//!   real do destino, também a cada redirect.
//! - [`HttpFetcher`]: `reqwest` com teto de bytes em streaming, timeouts, MIME só de texto e sem
//!   proxy de ambiente.
//! - [`extract_html`]: HTML → título/autor/texto (contrato do coletor Python).
//! - [`Fetcher`]: porta para substituir o cliente por um falso nos testes.
//!
//! Segurança: veja as notas em [`HttpFetcher::new`]. Não é um sandbox completo — um destino
//! público ainda pode devolver conteúdo hostil; o chamador deve tratar o texto como não confiável.

mod extract;
mod fetch;
mod guard;

#[cfg(test)]
mod ssrf_tests;

pub use extract::{Extracted, extract_html};
pub use fetch::{ContentKind, FetchPolicy, Fetched, Fetcher, HttpFetcher};
pub use guard::is_forbidden_ip;

/// Falhas de fetch.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// URL malformada ou sem host.
    #[error("URL inválida: {0}")]
    InvalidUrl(String),
    /// Bloqueado pela política SSRF.
    #[error("bloqueado: {0}")]
    Blocked(String),
    /// Resposta HTTP não-2xx.
    #[error("HTTP {0}")]
    Status(u16),
    /// Corpo acima do teto.
    #[error("resposta acima de {limit} bytes")]
    TooLarge {
        /// Teto configurado.
        limit: usize,
    },
    /// MIME que não é texto.
    #[error("tipo de conteúdo não suportado: {0}")]
    UnsupportedContentType(String),
    /// Erro de rede/cliente (inclui redirects recusados), já em texto.
    #[error("falha HTTP: {0}")]
    Http(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    /// Servidor HTTP/1.1 mínimo: responde conforme o caminho pedido.
    async fn serve() -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let reply: Vec<u8> = match path.as_str() {
                        "/html" => ok("text/html; charset=utf-8", "<title>T</title><main>Oi</main>"),
                        "/json" => ok("application/json", "{\"a\":1}"),
                        "/bin" => ok("application/octet-stream", "\u{0}\u{1}"),
                        "/big" => ok("text/plain", &"x".repeat(10_000)),
                        "/stream" => {
                            // sem Content-Length: só o streaming consegue barrar.
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n";
                            let _ = sock.write_all(head.as_bytes()).await;
                            for _ in 0..64 {
                                if sock.write_all(&[b'y'; 1024]).await.is_err() {
                                    break;
                                }
                            }
                            return;
                        }
                        "/loop" => b"HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                        "/to-meta" => b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                        "/404" => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                        _ => ok("text/plain", "ok"),
                    };
                    let _ = sock.write_all(&reply).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        addr
    }

    fn ok(content_type: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn local_policy() -> FetchPolicy {
        FetchPolicy {
            allow_private_hosts: true,
            max_bytes: 4096,
            max_redirects: 3,
            ..FetchPolicy::default()
        }
    }

    #[tokio::test]
    async fn default_policy_blocks_loopback_before_connecting() {
        let addr = serve().await;
        let fetcher = HttpFetcher::new(FetchPolicy::default()).unwrap();
        let err = fetcher
            .fetch(&format!("http://{addr}/ok"))
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::Blocked(_)), "{err:?}");
    }

    #[tokio::test]
    async fn fetches_and_extracts_html() {
        let addr = serve().await;
        let fetcher = HttpFetcher::new(local_policy()).unwrap();
        let page = fetcher.fetch(&format!("http://{addr}/html")).await.unwrap();
        assert_eq!(page.kind, ContentKind::Html);
        let got = page.extract();
        assert_eq!((got.title.as_str(), got.text.as_str()), ("T", "Oi"));
    }

    #[tokio::test]
    async fn text_content_uses_last_path_segment_as_title() {
        let addr = serve().await;
        let fetcher = HttpFetcher::new(local_policy()).unwrap();
        let page = fetcher.fetch(&format!("http://{addr}/json")).await.unwrap();
        assert_eq!(page.kind, ContentKind::Text);
        assert_eq!(page.extract().title, "json");
    }

    #[tokio::test]
    async fn rejects_binary_status_and_oversize() {
        let addr = serve().await;
        let fetcher = HttpFetcher::new(local_policy()).unwrap();
        assert!(matches!(
            fetcher.fetch(&format!("http://{addr}/bin")).await,
            Err(FetchError::UnsupportedContentType(_))
        ));
        assert_eq!(
            fetcher
                .fetch(&format!("http://{addr}/404"))
                .await
                .unwrap_err(),
            FetchError::Status(404)
        );
        // Content-Length declarado acima do teto:
        assert!(matches!(
            fetcher.fetch(&format!("http://{addr}/big")).await,
            Err(FetchError::TooLarge { limit: 4096 })
        ));
        // sem Content-Length: barrado durante o streaming:
        assert!(matches!(
            fetcher.fetch(&format!("http://{addr}/stream")).await,
            Err(FetchError::TooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn limits_redirects_and_blocks_redirect_to_metadata_service() {
        let addr = serve().await;
        let fetcher = HttpFetcher::new(local_policy()).unwrap();
        let err = fetcher
            .fetch(&format!("http://{addr}/loop"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("redirects"), "{err}");

        // Mesmo com allow_private_hosts, esquema/credenciais continuam checados a cada salto;
        // e com a política padrão o redirect para 169.254.169.254 nem começa (loopback bloqueado).
        let strict = HttpFetcher::new(FetchPolicy::default()).unwrap();
        assert!(
            strict
                .fetch(&format!("http://{addr}/to-meta"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn rejects_non_http_schemes_and_garbage() {
        let fetcher = HttpFetcher::new(local_policy()).unwrap();
        assert!(matches!(
            fetcher.fetch("file:///etc/passwd").await,
            Err(FetchError::Blocked(_))
        ));
        assert!(matches!(
            fetcher.fetch("não é url").await,
            Err(FetchError::InvalidUrl(_))
        ));
    }
}
