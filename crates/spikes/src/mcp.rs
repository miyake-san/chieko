//! Spike 0.5 — harness de stdio: sobe um servidor MCP como processo filho, manda uma linha JSON por
//! passo e registra o que (e se) ele responde. Serve igualmente `kit_server` e `rmcp_server`.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

/// Versão por requisição (era moderna).
pub const PV_KEY: &str = "io.modelcontextprotocol/protocolVersion";
/// Capacidades do cliente por requisição (era moderna).
pub const CC_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

/// O que veio de volta de um passo.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Linha JSON válida.
    Json(Value),
    /// Linha de stdout que NÃO é JSON (violaria o transporte).
    NotJson(String),
    /// Nada dentro do prazo.
    Silence,
    /// O processo encerrou (stdout fechado).
    Closed,
}

impl Reply {
    /// Texto curto para tabelas.
    #[must_use]
    pub fn brief(&self) -> String {
        match self {
            Self::Json(v) => {
                if let Some(e) = v.get("error") {
                    let data = e
                        .get("data")
                        .map_or(String::new(), |d| format!(" data={d}"));
                    format!(
                        "erro {} «{}»{data}",
                        e["code"],
                        e["message"].as_str().unwrap_or("")
                    )
                } else {
                    let r = &v["result"];
                    let mut parts = Vec::new();
                    if let Some(pv) = r.get("protocolVersion") {
                        parts.push(format!("protocolVersion={pv}"));
                    }
                    if let Some(sv) = r.get("supportedVersions") {
                        parts.push(format!("supportedVersions={sv}"));
                    }
                    if let Some(rt) = r.get("resultType") {
                        parts.push(format!("resultType={rt}"));
                    }
                    if let Some(t) = r.get("tools").and_then(Value::as_array) {
                        parts.push(format!("tools={}", t.len()));
                    }
                    if let Some(c) = r.get("content") {
                        parts.push(format!("content={c}"));
                    }
                    if let Some(flag) = r.get("isError") {
                        parts.push(format!("isError={flag}"));
                    }
                    if parts.is_empty() {
                        parts.push(format!("result={r}"));
                    }
                    parts.join(" ")
                }
            }
            Self::NotJson(s) => format!("STDOUT NÃO-JSON: {s}"),
            Self::Silence => "(sem resposta)".to_owned(),
            Self::Closed => "(processo encerrou)".to_owned(),
        }
    }
}

/// Uma sessão stdio com um servidor.
#[derive(Debug)]
pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: tokio::io::Lines<BufReader<ChildStdout>>,
}

impl Session {
    /// Sobe o binário. `stderr` é descartado (logs não fazem parte do protocolo).
    ///
    /// # Errors
    ///
    /// Falha de `spawn`.
    pub fn spawn(binary: &Path) -> std::io::Result<Self> {
        let mut child = Command::new(binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .map(|s| BufReader::new(s).lines())
            .ok_or_else(|| std::io::Error::other("stdout indisponível"))?;
        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    /// Envia uma linha crua (inclui lixo não-JSON de propósito).
    ///
    /// # Errors
    ///
    /// Escrita no stdin do filho.
    pub async fn send_raw(&mut self, line: &str) -> std::io::Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(std::io::Error::other("stdin fechado"));
        };
        stdin.write_all(line.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await
    }

    /// Espera uma linha de resposta por até `wait`.
    pub async fn recv(&mut self, wait: Duration) -> Reply {
        match timeout(wait, self.stdout.next_line()).await {
            Err(_) => Reply::Silence,
            Ok(Ok(None) | Err(_)) => Reply::Closed,
            Ok(Ok(Some(line))) => {
                serde_json::from_str(&line).map_or(Reply::NotJson(line), Reply::Json)
            }
        }
    }

    /// Envia `msg` e, se for uma requisição (tem `id`), espera a resposta.
    pub async fn step(&mut self, msg: &Value, wait: Duration) -> Option<Reply> {
        if self.send_raw(&msg.to_string()).await.is_err() {
            return Some(Reply::Closed);
        }
        msg.get("id")?;
        Some(self.recv(wait).await)
    }

    /// Fecha o stdin e diz se o processo terminou sozinho em `wait` (EOF limpo).
    pub async fn close_and_wait(&mut self, wait: Duration) -> bool {
        self.stdin = None;
        timeout(wait, self.child.wait()).await.is_ok()
    }
}

/// Mensagens JSON-RPC prontas.
pub mod msg {
    use super::{CC_KEY, PV_KEY, Value, json};

    /// `initialize` legacy.
    #[must_use]
    pub fn initialize(id: u64, version: &str) -> Value {
        json!({"jsonrpc":"2.0","id":id,"method":"initialize","params":{
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": {"name": "spike-client", "version": "0.0.0"}}})
    }

    /// `notifications/initialized`.
    #[must_use]
    pub fn initialized() -> Value {
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    }

    /// Requisição moderna: versão (e opcionalmente capacidades) em `_meta`.
    #[must_use]
    pub fn modern(id: u64, method: &str, version: &str, with_caps: bool, extra: Value) -> Value {
        let mut meta = json!({ PV_KEY: version });
        if with_caps {
            meta[CC_KEY] = json!({});
            meta["io.modelcontextprotocol/clientInfo"] =
                json!({"name":"spike-client","version":"0.0.0"});
        }
        let mut params = json!({ "_meta": meta });
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
    }

    /// Requisição sem `_meta` e sem handshake prévio.
    #[must_use]
    pub fn bare(id: u64, method: &str, params: Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
    }
}

/// Um cenário: passos enviados numa sessão NOVA.
#[derive(Debug)]
pub struct Scenario {
    /// Identificador curto.
    pub id: &'static str,
    /// O que o cenário mostra.
    pub what: &'static str,
    /// Passos (linhas cruas; use `Step::Json` para requisições bem-formadas).
    pub steps: Vec<Step>,
}

/// Um passo do cenário.
#[derive(Debug)]
pub enum Step {
    /// Mensagem JSON-RPC.
    Json(Value),
    /// Linha crua (JSON malformado).
    Raw(&'static str),
}

/// Resultado de um cenário: uma resposta por requisição + se o EOF encerrou limpo.
#[derive(Debug)]
pub struct Outcome {
    /// Cenário.
    pub id: &'static str,
    /// Respostas, na ordem das requisições (notificações não entram).
    pub replies: Vec<Reply>,
    /// `true` se o processo saiu por si só quando o stdin fechou.
    pub exited_on_eof: bool,
}

/// Roda um cenário contra `binary`.
///
/// # Errors
///
/// Falha ao subir o processo.
pub async fn run_scenario(
    binary: &Path,
    scenario: &Scenario,
    wait: Duration,
) -> std::io::Result<Outcome> {
    let mut session = Session::spawn(binary)?;
    let mut replies = Vec::new();
    for step in &scenario.steps {
        match step {
            Step::Json(value) => {
                if let Some(reply) = session.step(value, wait).await {
                    replies.push(reply);
                }
            }
            Step::Raw(line) => {
                let _ = session.send_raw(line).await;
                replies.push(session.recv(wait).await);
            }
        }
    }
    let exited_on_eof = session.close_and_wait(Duration::from_secs(3)).await;
    Ok(Outcome {
        id: scenario.id,
        replies,
        exited_on_eof,
    })
}

/// A matriz do spike: as 5 revisões + casos de borda.
#[must_use]
pub fn scenarios() -> Vec<Scenario> {
    let echo = |id| {
        msg::bare(
            id,
            "tools/call",
            json!({"name":"echo","arguments":{"text":"oi"}}),
        )
    };
    let mut list = Vec::new();
    for (id, version) in [
        ("L1", "2024-11-05"),
        ("L2", "2025-03-26"),
        ("L3", "2025-06-18"),
        ("L4", "2025-11-25"),
    ] {
        list.push(Scenario {
            id,
            what: match version {
                "2024-11-05" => "initialize 2024-11-05 → tools/list → tools/call",
                "2025-03-26" => "initialize 2025-03-26 → tools/list → tools/call",
                "2025-06-18" => "initialize 2025-06-18 → tools/list → tools/call",
                _ => "initialize 2025-11-25 → tools/list → tools/call",
            },
            steps: vec![
                Step::Json(msg::initialize(1, version)),
                Step::Json(msg::initialized()),
                Step::Json(msg::bare(2, "tools/list", json!({}))),
                Step::Json(echo(3)),
            ],
        });
    }
    list.push(Scenario {
        id: "L5",
        what: "initialize com versão futura desconhecida (2099-01-01)",
        steps: vec![Step::Json(msg::initialize(1, "2099-01-01"))],
    });
    list.push(Scenario {
        id: "M1",
        what: "server/discover moderno, sem handshake",
        steps: vec![Step::Json(msg::modern(
            1,
            "server/discover",
            "2026-07-28",
            true,
            json!({}),
        ))],
    });
    list.push(Scenario {
        id: "M2",
        what: "server/discover moderno → tools/list moderno → tools/call moderno (sem initialize)",
        steps: vec![
            Step::Json(msg::modern(
                1,
                "server/discover",
                "2026-07-28",
                true,
                json!({}),
            )),
            Step::Json(msg::modern(2, "tools/list", "2026-07-28", true, json!({}))),
            Step::Json(msg::modern(
                3,
                "tools/call",
                "2026-07-28",
                true,
                json!({"name":"echo","arguments":{"text":"oi"}}),
            )),
        ],
    });
    list.push(Scenario {
        id: "M3",
        what: "tools/list moderno com versão desconhecida (2027-01-01)",
        steps: vec![Step::Json(msg::modern(
            1,
            "tools/list",
            "2027-01-01",
            true,
            json!({}),
        ))],
    });
    list.push(Scenario {
        id: "M4",
        what: "tools/list moderno SEM clientCapabilities",
        steps: vec![Step::Json(msg::modern(
            1,
            "tools/list",
            "2026-07-28",
            false,
            json!({}),
        ))],
    });
    list.push(Scenario {
        id: "M5",
        what: "server/discover sem _meta algum",
        steps: vec![Step::Json(msg::bare(1, "server/discover", json!({})))],
    });
    list.push(Scenario {
        id: "M6",
        what: "server/discover com versão desconhecida (sonda do cliente)",
        steps: vec![Step::Json(msg::modern(
            1,
            "server/discover",
            "2099-01-01",
            true,
            json!({}),
        ))],
    });
    list.push(Scenario {
        id: "U1",
        what: "método desconhecido ANTES de initialize",
        steps: vec![Step::Json(msg::bare(1, "foo/bar", json!({})))],
    });
    list.push(Scenario {
        id: "U2",
        what: "tools/list ANTES de initialize e sem _meta",
        steps: vec![Step::Json(msg::bare(1, "tools/list", json!({})))],
    });
    list.push(Scenario {
        id: "U3",
        what: "ping ANTES de initialize",
        steps: vec![Step::Json(msg::bare(1, "ping", json!({})))],
    });
    list.push(Scenario {
        id: "M7",
        what: "ping moderno (removido em 2026-07-28)",
        steps: vec![Step::Json(msg::modern(
            1,
            "ping",
            "2026-07-28",
            true,
            json!({}),
        ))],
    });
    list.push(Scenario {
        id: "U4",
        what: "JSON malformado, depois initialize válido (o processo sobrevive?)",
        steps: vec![
            Step::Raw("{isto não é json"),
            Step::Json(msg::initialize(1, "2025-06-18")),
        ],
    });
    list.push(Scenario {
        id: "U5",
        what: "probe do cliente: server/discover moderno → (erro/silêncio) → initialize legacy",
        steps: vec![
            Step::Json(msg::modern(
                1,
                "server/discover",
                "2026-07-28",
                true,
                json!({}),
            )),
            Step::Json(msg::initialize(2, "2025-11-25")),
            Step::Json(msg::initialized()),
            Step::Json(msg::bare(3, "tools/list", json!({}))),
        ],
    });
    list.push(Scenario {
        id: "T1",
        what: "initialize → tools/call de tool inexistente",
        steps: vec![
            Step::Json(msg::initialize(1, "2025-06-18")),
            Step::Json(msg::initialized()),
            Step::Json(msg::bare(
                2,
                "tools/call",
                json!({"name":"nao_existe","arguments":{}}),
            )),
        ],
    });
    list.push(Scenario {
        id: "T2",
        what: "initialize → tools/call echo com argumento inválido",
        steps: vec![
            Step::Json(msg::initialize(1, "2025-06-18")),
            Step::Json(msg::initialized()),
            Step::Json(msg::bare(
                2,
                "tools/call",
                json!({"name":"echo","arguments":{"text":42}}),
            )),
        ],
    });
    list
}
