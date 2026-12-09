//! DNS pinning / DNS rebinding e revalidação de redirects (ADR-013 R2, Grill Me).
//!
//! Sem rede e sem DNS real: o resolvedor é injetado (`Lookup`) e responde o que o teste mandar;
//! o único socket é um servidor HTTP em `127.0.0.1:0`. O predicado de IP proibido dos testes
//! de ponta a ponta aceita só o loopback (para alcançar o servidor local) e continua barrando o
//! resto; a validação de URL de cada redirect (`validate_url`) roda **de verdade**, com
//! `allow_private_hosts = false`.

use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use reqwest::dns::{Name, Resolve};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use crate::{
    FetchError, FetchPolicy, Fetcher, HttpFetcher,
    fetch::{GuardedResolver, Lookup, filter_allowed},
    is_forbidden_ip,
};

const LOOPBACK: &str = "127.0.0.1";
const PRIVATE: &str = "10.0.0.5";
const PUBLIC: &str = "8.8.8.8";

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn sock(s: &str) -> SocketAddr {
    SocketAddr::new(ip(s), 0)
}

/// DNS roteirizado: por host, uma fila de respostas. A última resposta se repete.
#[derive(Debug, Clone, Default)]
struct Scripted {
    answers: Arc<Mutex<HashMap<String, VecDeque<Vec<IpAddr>>>>>,
    calls: Arc<AtomicUsize>,
}

impl Scripted {
    fn host(self, name: &str, answers: &[&[&str]]) -> Self {
        let queue = answers
            .iter()
            .map(|set| set.iter().map(|s| ip(s)).collect())
            .collect();
        self.answers.lock().unwrap().insert(name.to_owned(), queue);
        self
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Lookup for Scripted {
    fn lookup(
        &self,
        host: &str,
    ) -> impl std::future::Future<Output = std::io::Result<Vec<SocketAddr>>> + Send {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let result = {
            let mut all = self.answers.lock().unwrap();
            match all.get_mut(host) {
                Some(queue) => {
                    let set = if queue.len() > 1 {
                        queue.pop_front()
                    } else {
                        queue.front().cloned()
                    };
                    Ok(set
                        .unwrap_or_default()
                        .into_iter()
                        .map(|addr| SocketAddr::new(addr, 0))
                        .collect())
                }
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("sem resposta DNS roteirizada para {host}"),
                )),
            }
        };
        async move { result }
    }
}

/// Servidor de teste. `hits` conta as requisições que **chegaram** ao socket.
struct Server {
    port: u16,
    hits: Arc<AtomicUsize>,
}

async fn serve() -> Server {
    let listener = TcpListener::bind((LOOPBACK, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                counter.fetch_add(1, Ordering::SeqCst);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let redirect_to = |location: String| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                };
                let reply = match path.as_str() {
                    "/hop-ok" => redirect_to(format!("http://ok.test:{port}/ok")),
                    "/to-meta" => redirect_to("http://169.254.169.254/latest/meta-data".into()),
                    "/to-localhost" => redirect_to(format!("http://localhost:{port}/ok")),
                    "/to-mapped" => redirect_to(format!("http://[::ffff:127.0.0.1]:{port}/ok")),
                    "/to-nat64" => redirect_to(format!("http://[64:ff9b::7f00:1]:{port}/ok")),
                    "/to-6to4" => redirect_to(format!("http://[2002:7f00:1::]:{port}/ok")),
                    "/to-private-name" => redirect_to(format!("http://internal.test:{port}/ok")),
                    "/to-file" => redirect_to("file:///etc/passwd".into()),
                    "/to-creds" => redirect_to(format!("http://user:pw@ok.test:{port}/ok")),
                    "/rebind-hop" => redirect_to(format!("http://rebind.test:{port}/ok")),
                    _ => {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                            .to_owned()
                    }
                };
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Server { port, hits }
}

/// Só o loopback passa (para alcançar o servidor local); todo o resto segue a regra real.
fn only_loopback_is_allowed(addr: IpAddr) -> bool {
    is_forbidden_ip(addr) && !addr.is_loopback()
}

fn fetcher(dns: Scripted) -> HttpFetcher {
    let policy = FetchPolicy {
        allow_private_hosts: false, // a validação de URL por salto é a de produção
        max_bytes: 4096,
        max_redirects: 5,
        connect_timeout: Duration::from_secs(2),
        timeout: Duration::from_secs(5),
        ..FetchPolicy::default()
    };
    HttpFetcher::with_resolver(
        policy,
        GuardedResolver::with_predicate(dns, only_loopback_is_allowed),
    )
    .unwrap()
}

fn error_text(err: &FetchError) -> String {
    match err {
        FetchError::Http(msg) | FetchError::Blocked(msg) => msg.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------- filtro / resolvedor

#[test]
fn filter_keeps_only_allowed_addresses_in_order() {
    let resolved = vec![
        sock(PRIVATE),
        sock(PUBLIC),
        sock("::ffff:127.0.0.1"),
        sock("1.1.1.1"),
        sock("fe80::1"),
        sock("2606:4700:4700::1111"),
    ];
    let kept = filter_allowed("x.test", resolved, is_forbidden_ip).unwrap();
    assert_eq!(
        kept,
        vec![sock(PUBLIC), sock("1.1.1.1"), sock("2606:4700:4700::1111")]
    );
}

#[test]
fn filter_fails_closed_on_all_internal_or_empty_answers() {
    for set in [
        vec![sock(PRIVATE)],
        vec![sock(LOOPBACK), sock("::1"), sock("169.254.169.254")],
        vec![sock("::ffff:10.0.0.1"), sock("64:ff9b::a00:1")],
        vec![],
    ] {
        let err = filter_allowed("x.test", set.clone(), is_forbidden_ip).unwrap_err();
        assert!(err.contains("x.test"), "{set:?}: {err}");
    }
}

#[tokio::test]
async fn resolver_returns_only_the_public_subset_of_a_mixed_answer() {
    let dns = Scripted::default().host("mixed.test", &[&[PRIVATE, PUBLIC, LOOPBACK]]);
    let resolver = GuardedResolver::new(dns.clone(), false);
    let addrs: Vec<SocketAddr> = resolver
        .resolve("mixed.test".parse::<Name>().unwrap())
        .await
        .ok()
        .unwrap()
        .collect();
    assert_eq!(addrs, vec![sock(PUBLIC)]);
    assert_eq!(
        dns.calls(),
        1,
        "uma única consulta: nada a re-resolver depois"
    );
}

#[tokio::test]
async fn resolver_refuses_hosts_that_resolve_only_to_internal_addresses() {
    let dns = Scripted::default().host("evil.test", &[&[LOOPBACK, "192.168.1.1", "::1"]]);
    let resolver = GuardedResolver::new(dns, false);
    let err = resolver
        .resolve("evil.test".parse::<Name>().unwrap())
        .await
        .err()
        .map(|e| e.to_string());
    assert!(
        err.as_deref()
            .is_some_and(|m| m.contains("evil.test") && m.contains("não permitidos")),
        "{err:?}"
    );
}

#[tokio::test]
async fn resolver_does_not_cache_so_each_connection_is_filtered_again() {
    // 1ª consulta "pública", 2ª "interna": o mesmo nome muda de resposta (rebinding).
    let dns = Scripted::default().host("rebind.test", &[&[PUBLIC], &[LOOPBACK]]);
    let resolver = GuardedResolver::new(dns.clone(), false);
    let name = || "rebind.test".parse::<Name>().unwrap();

    assert_eq!(
        resolver
            .resolve(name())
            .await
            .ok()
            .unwrap()
            .collect::<Vec<_>>(),
        vec![sock(PUBLIC)]
    );
    assert!(
        resolver.resolve(name()).await.is_err(),
        "a 2ª resposta (interna) tem de ser barrada, não reaproveitar a 1ª"
    );
    assert_eq!(dns.calls(), 2);
}

#[tokio::test]
async fn allow_private_resolver_passes_everything_through() {
    let dns = Scripted::default().host("lab.test", &[&[LOOPBACK, PRIVATE]]);
    let resolver = GuardedResolver::new(dns, true);
    let addrs: Vec<SocketAddr> = resolver
        .resolve("lab.test".parse::<Name>().unwrap())
        .await
        .ok()
        .unwrap()
        .collect();
    assert_eq!(addrs, vec![sock(LOOPBACK), sock(PRIVATE)]);
}

#[tokio::test]
async fn lookup_errors_propagate_instead_of_falling_back_to_anything() {
    let resolver = GuardedResolver::new(Scripted::default(), false);
    let err = resolver
        .resolve("nxdomain.test".parse::<Name>().unwrap())
        .await
        .err()
        .map(|e| e.to_string());
    assert!(
        err.as_deref().is_some_and(|m| m.contains("nxdomain.test")),
        "{err:?}"
    );
}

// ---------------------------------------------------------------- ponta a ponta (loopback)

#[tokio::test]
async fn connects_only_to_filtered_addresses_and_resolves_exactly_once() {
    let server = serve().await;
    // O 1º endereço é interno: se o filtro falhasse, o connect iria para 10.0.0.5 e estouraria
    // o connect_timeout. Só o loopback sobrevive ao filtro.
    let dns = Scripted::default().host("ok.test", &[&[PRIVATE, LOOPBACK]]);
    let fetcher = fetcher(dns.clone());

    let page = fetcher
        .fetch(&format!("http://ok.test:{}/ok", server.port))
        .await
        .unwrap();
    assert_eq!(page.body, "ok");
    assert_eq!(
        dns.calls(),
        1,
        "DNS pinning: o IP conectado é o validado; não há 2ª resolução entre a checagem e o connect"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn host_resolving_only_to_internal_ip_never_reaches_the_network() {
    let server = serve().await;
    let dns = Scripted::default().host("internal.test", &[&[PRIVATE, "192.168.0.9"]]);
    let err = fetcher(dns)
        .fetch(&format!("http://internal.test:{}/ok", server.port))
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::Http(_)), "{err:?}");
    assert!(error_text(&err).contains("não permitidos"), "{err}");
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn rebinding_between_two_fetches_is_caught_on_the_second_connection() {
    let server = serve().await;
    // Resolve para o servidor (permitido pelo predicado de teste) e depois para 10.0.0.5.
    let dns = Scripted::default().host("rebind.test", &[&[LOOPBACK], &[PRIVATE]]);
    let fetcher = fetcher(dns.clone());
    let url = format!("http://rebind.test:{}/ok", server.port);

    assert_eq!(fetcher.fetch(&url).await.unwrap().body, "ok");
    let err = fetcher.fetch(&url).await.unwrap_err();
    assert!(error_text(&err).contains("não permitidos"), "{err}");
    assert_eq!(dns.calls(), 2, "cada conexão nova consulta o DNS de novo");
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        1,
        "a 2ª requisição não chegou ao socket"
    );
}

#[tokio::test]
async fn rebinding_in_the_middle_of_a_redirect_chain_is_caught() {
    let server = serve().await;
    let dns = Scripted::default().host("rebind.test", &[&[LOOPBACK], &[PRIVATE]]);
    let err = fetcher(dns.clone())
        .fetch(&format!("http://rebind.test:{}/rebind-hop", server.port))
        .await
        .unwrap_err();
    assert!(error_text(&err).contains("não permitidos"), "{err}");
    assert_eq!(dns.calls(), 2);
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        1,
        "só o 1º salto foi atendido"
    );
}

#[tokio::test]
async fn every_redirect_hop_is_revalidated() {
    // (rota, trecho esperado na mensagem). Cada uma redireciona o 1º salto (permitido) para um
    // destino que a política tem de recusar; nenhum 2º salto pode chegar ao servidor.
    let cases = [
        ("/to-meta", "endereço não permitido"),
        ("/to-localhost", "host local não permitido"),
        ("/to-mapped", "endereço não permitido"),
        ("/to-nat64", "endereço não permitido"),
        ("/to-6to4", "endereço não permitido"),
        ("/to-private-name", "não permitidos"),
        ("/to-creds", "credenciais embutidas"),
    ];
    let server = serve().await;
    let dns = Scripted::default()
        .host("ok.test", &[&[LOOPBACK]])
        .host("internal.test", &[&[PRIVATE]]);
    let fetcher = fetcher(dns);

    for (route, expected) in cases {
        let before = server.hits.load(Ordering::SeqCst);
        let err = fetcher
            .fetch(&format!("http://ok.test:{}{route}", server.port))
            .await
            .unwrap_err();
        assert!(
            matches!(err, FetchError::Http(_)),
            "{route}: esperava erro de redirect recusado, veio {err:?}"
        );
        assert!(
            error_text(&err).contains(expected),
            "{route}: {err} (esperava conter {expected:?})"
        );
        assert_eq!(
            server.hits.load(Ordering::SeqCst) - before,
            1,
            "{route}: só o 1º salto pode ter chegado ao servidor"
        );
    }
}

#[tokio::test]
async fn redirect_to_a_non_http_scheme_is_never_followed() {
    // O `reqwest` não chama a política para esquemas que não são http(s): devolve o próprio
    // 302, que o fetcher reporta como `Status(302)`. Nenhuma conexão extra é aberta.
    let server = serve().await;
    let dns = Scripted::default().host("ok.test", &[&[LOOPBACK]]);
    let err = fetcher(dns)
        .fetch(&format!("http://ok.test:{}/to-file", server.port))
        .await
        .unwrap_err();
    assert_eq!(err, FetchError::Status(302));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_redirect_to_an_allowed_host_is_still_followed() {
    // Controle positivo: sem ele os testes acima passariam mesmo se todo redirect falhasse.
    let server = serve().await;
    let dns = Scripted::default().host("ok.test", &[&[LOOPBACK]]);
    let page = fetcher(dns)
        .fetch(&format!("http://ok.test:{}/hop-ok", server.port))
        .await
        .unwrap();
    assert_eq!(page.body, "ok");
    assert_eq!(page.url.path(), "/ok");
    assert_eq!(server.hits.load(Ordering::SeqCst), 2);
}
