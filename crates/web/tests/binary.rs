//! Testes do **binário** `chieko-web` (ADR-013 R3, WEB-1): a recusa de bind sem token e a
//! política de `Host`/`Origin` valem no processo real, não só nas funções.
//!
//! Os testes de "sobe e responde" abrem sockets TCP reais em `127.0.0.1`/`0.0.0.0` (porta 0).
//! Se o ambiente não permitir bind/connect, eles falham com o erro do SO — não são pulados.

// Crate de teste de integração: os helpers (fora de `#[test]`) também podem falhar com panic.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_chieko-web");
const WAIT: Duration = Duration::from_secs(20);

/// Filho que é morto ao sair do escopo (um servidor esquecido seguraria o `cargo test`).
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn base_command(dir: &std::path::Path) -> Command {
    let mut cmd = Command::new(BIN);
    cmd.env_clear()
        .env("RUST_LOG", "info")
        .env("NO_COLOR", "1")
        .env("CHIEKO_VAULT_PATH", dir.join("vault"))
        .env("CHIEKO_DB_PATH", dir.join("chieko.db"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    cmd
}

/// Roda até terminar (com prazo). `None` = ainda vivo após o prazo (e foi morto).
fn run_to_exit(mut cmd: Command) -> Option<(std::process::ExitStatus, String)> {
    let mut child = cmd.spawn().unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            return Some((status, stderr));
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Sobe o servidor e devolve (processo, porta) lida do log `chieko-web em http://IP:PORTA`.
fn start(mut cmd: Command) -> (Proc, u16) {
    let mut child = cmd.spawn().unwrap();
    let stderr = child.stderr.take().unwrap();
    let proc = Proc(child);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) => {
                if let Some(rest) = line.split("http://").nth(1) {
                    let authority: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '[' | ']'))
                        .collect();
                    if let Some(port) = authority.rsplit(':').next().and_then(|p| p.parse().ok()) {
                        return (proc, port);
                    }
                }
                seen.push(line);
            }
            Err(_) => break,
        }
    }
    panic!("o servidor não anunciou o endereço em {WAIT:?}; stderr até aqui: {seen:#?}");
}

/// HTTP/1.1 cru: devolve o código de status.
fn request(port: u16, path: &str, headers: &[(&str, &str)]) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut req = format!("GET {path} HTTP/1.1\r\nConnection: close\r\n");
    for (name, value) in headers {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    raw.split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("resposta HTTP inválida: {raw:?}"))
}

#[test]
fn refuses_to_start_off_loopback_without_a_token_web1() {
    for host in ["0.0.0.0", "::", "192.168.1.10", "::ffff:127.0.0.1"] {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = base_command(dir.path());
        cmd.env("CHIEKO_WEB_HOST", host).env("CHIEKO_WEB_PORT", "0");
        let (status, stderr) = run_to_exit(cmd)
            .unwrap_or_else(|| panic!("{host}: o processo deveria ter recusado e saído"));
        assert!(!status.success(), "{host}: deveria sair com erro");
        assert!(stderr.contains("CHIEKO_WEB_TOKEN"), "{host}: {stderr}");
    }
}

#[test]
fn an_empty_token_does_not_count_as_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = base_command(dir.path());
    cmd.env("CHIEKO_WEB_HOST", "0.0.0.0")
        .env("CHIEKO_WEB_PORT", "0")
        .env("CHIEKO_WEB_TOKEN", "");
    let (status, stderr) = run_to_exit(cmd).expect("deveria ter saído");
    assert!(!status.success());
    assert!(stderr.contains("CHIEKO_WEB_TOKEN"), "{stderr}");
}

#[test]
fn loopback_without_token_serves_but_rejects_forged_host_and_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = base_command(dir.path());
    cmd.env("CHIEKO_WEB_HOST", "127.0.0.1")
        .env("CHIEKO_WEB_PORT", "0");
    let (_proc, port) = start(cmd);

    let local = format!("localhost:{port}");
    assert_eq!(request(port, "/health", &[("Host", &local)]), 200);
    assert_eq!(request(port, "/knowledge", &[("Host", &local)]), 200);
    assert_eq!(
        request(
            port,
            "/knowledge",
            &[
                ("Host", &local),
                ("Origin", &format!("http://localhost:{port}"))
            ]
        ),
        200
    );
    // DNS rebinding: o navegador acha que fala com evil.example, mas o TCP vai ao loopback.
    assert_eq!(
        request(port, "/knowledge", &[("Host", "evil.example")]),
        403
    );
    assert_eq!(
        request(
            port,
            "/health",
            &[("Host", &format!("evil.example:{port}"))]
        ),
        403
    );
    assert_eq!(
        request(
            port,
            "/knowledge",
            &[("Host", &local), ("Origin", "http://evil.example")]
        ),
        403
    );
    assert_eq!(
        request(port, "/knowledge", &[("Host", &local), ("Origin", "null")]),
        403
    );
}

#[test]
fn wildcard_allowed_hosts_turns_the_check_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = base_command(dir.path());
    cmd.env("CHIEKO_WEB_HOST", "127.0.0.1")
        .env("CHIEKO_WEB_PORT", "0")
        .env("CHIEKO_WEB_ALLOWED_HOSTS", "*");
    let (_proc, port) = start(cmd);
    assert_eq!(request(port, "/health", &[("Host", "evil.example")]), 200);
}

#[test]
fn custom_allowed_hosts_replace_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = base_command(dir.path());
    cmd.env("CHIEKO_WEB_HOST", "127.0.0.1")
        .env("CHIEKO_WEB_PORT", "0")
        .env("CHIEKO_WEB_ALLOWED_HOSTS", "chieko.lan");
    let (_proc, port) = start(cmd);
    assert_eq!(
        request(port, "/health", &[("Host", "chieko.lan:8080")]),
        200
    );
    assert_eq!(request(port, "/health", &[("Host", "localhost")]), 403);
}

#[test]
fn off_loopback_with_token_requires_the_bearer_on_every_protected_route() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = base_command(dir.path());
    cmd.env("CHIEKO_WEB_HOST", "0.0.0.0")
        .env("CHIEKO_WEB_PORT", "0")
        .env("CHIEKO_WEB_TOKEN", "t0ken-de-teste");
    let (_proc, port) = start(cmd);

    assert_eq!(request(port, "/health", &[("Host", "x")]), 200);
    assert_eq!(request(port, "/knowledge", &[("Host", "x")]), 401);
    assert_eq!(
        request(
            port,
            "/knowledge",
            &[("Host", "x"), ("Authorization", "Bearer errado")]
        ),
        401
    );
    assert_eq!(
        request(
            port,
            "/knowledge",
            &[("Host", "x"), ("Authorization", "Bearer t0ken-de-teste")]
        ),
        200
    );
    // Fora de loopback o Host não é restringido por padrão: o token é a fronteira.
    assert_eq!(
        request(
            port,
            "/knowledge",
            &[
                ("Host", "qualquer.nome"),
                ("Authorization", "Bearer t0ken-de-teste")
            ]
        ),
        200
    );
}
