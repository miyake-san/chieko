//! Servidor MCP do **modo harness**.
//!
//! O agente que chama (Claude Desktop, Copilot, Codex…) já tem busca na web e um modelo. Este
//! servidor não chama LLM nenhuma: ele dirige a `ResearchMachine` (determinística) e devolve, a
//! cada passo, as **tarefas** que só o agente sabe fazer. O que é do servidor (ler páginas com
//! guard SSRF, gravar o relatório no cofre) ele faz sozinho.
//!
//! Protocolo (3 tools): `research_start` → tarefas → agente executa → `research_submit` → novas
//! tarefas … → `done`. `research_next` reconsulta as tarefas em aberto (idempotente).
//!
//! O log de eventos de cada pesquisa fica em SQLite (`kit-fsm-sqlite`, arquivo `runs_db`): se o
//! servidor reinicia, `research_next`/`research_submit` com um `run_id` desconhecido ao processo
//! **retomam** a pesquisa reaplicando o log (mesmas tarefas, mesmos `task_id`).
//!
//! Nenhuma E/S síncrona roda na thread do runtime: abrir o arquivo SQLite
//! (`SqliteEventStore::open`) roda em `spawn_blocking`, a leitura do log usa
//! `HarnessDriver::open_async`, cada `append` do driver roda em `spawn_blocking` e a gravação do
//! relatório (`VaultPersister`) também. Limite conhecido: o modo multiprocesso no mesmo `run_id`
//! é detectado (`LogDiverged`), não coordenado.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

use chieko_core::ChiekoConfig;
use chieko_executor::{ExecError, HarnessDriver, Status, Submission, VaultPersister};
use chieko_research::{Phase, ResearchConfig};
use chieko_store::Vault;
use chrono::Utc;
use kit_fsm_sqlite::SqliteEventStore;
use kit_mcp::{Server, ServerInfo, ToolError, ToolHandler, ToolOutput, ToolSpec, parse_args};
use kit_web_fetch::{FetchError, FetchPolicy, Fetched, Fetcher, HttpFetcher};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// Onde vive o log de eventos de cada pesquisa.
pub type RunStore = SqliteEventStore;

/// Máximo de pesquisas simultâneas no processo.
pub const MAX_RUNS: usize = 64;

/// Tools do servidor.
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "research_start",
        description: "Start a deterministic research run on a question. Returns {run_id, state}. \
When state.status is 'waiting', perform every task in state.tasks yourself and report back with \
research_submit: kind 'search' = run a web search for task.query with your own search tool and \
submit the result URLs; kind 'llm' = answer task.request as STRICT JSON (GapCheck -> \
{\"need_more\": bool, \"questions\": [..]}; Synthesize -> {\"report\": \"markdown citing sources \
as [1], [2] by position in request.evidence\"}). The server fetches pages and saves the report \
itself. Stop when state.status is 'done' or 'failed'.",
        input_schema: r#"{"type":"object","properties":{"question":{"type":"string","description":"Research question"},"max_iterations":{"type":"integer","minimum":1,"maximum":10},"max_sources":{"type":"integer","minimum":1,"maximum":50},"max_queries_per_round":{"type":"integer","minimum":1,"maximum":10}},"required":["question"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "research_next",
        description: "Return the current state of a research run and the tasks still open. Safe \
to call repeatedly (idempotent); also resumes server-side work (page fetches, saving).",
        input_schema: r#"{"type":"object","properties":{"run_id":{"type":"string"}},"required":["run_id"]}"#,
        mutating: true,
    },
    ToolSpec {
        name: "research_submit",
        description: "Answer one open task of a research run. Returns the new state with the \
next tasks. A task_id can be answered once; answering twice or an outdated task is an error. If \
you cannot do a task, submit kind 'error' with a reason so the run can retry or fail.",
        input_schema: r#"{"type":"object","properties":{"run_id":{"type":"string"},"submission":{"type":"object","properties":{"kind":{"type":"string","enum":["search","llm","error"]},"task_id":{"type":"string"},"hits":{"type":"array","items":{"type":"object","properties":{"url":{"type":"string"},"title":{"type":"string"}},"required":["url"]}},"output":{"type":"object"},"error":{"type":"string"}},"required":["kind","task_id"]}},"required":["run_id","submission"]}"#,
        mutating: true,
    },
];

/// Identidade do servidor.
pub const INFO: ServerInfo = ServerInfo {
    name: "chieko-harness-server",
    version: env!("CARGO_PKG_VERSION"),
};

/// Compartilha um [`Fetcher`] entre as pesquisas.
#[derive(Debug)]
pub struct Shared<F>(Arc<F>);

impl<F> Clone for Shared<F> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<F: Fetcher + Send + Sync> Fetcher for Shared<F> {
    fn fetch(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
        self.0.fetch(url)
    }
}

type Driver<F> = HarnessDriver<Shared<F>, VaultPersister, RunStore>;
type Slot<F> = Arc<tokio::sync::Mutex<Driver<F>>>;

#[derive(Deserialize)]
struct StartArgs {
    question: String,
    max_iterations: Option<u32>,
    max_sources: Option<usize>,
    max_queries_per_round: Option<usize>,
}

#[derive(Deserialize)]
struct RunArgs {
    run_id: String,
}

#[derive(Deserialize)]
struct SubmitArgs {
    run_id: String,
    submission: Value,
}

/// Handler. Genérico no `Fetcher` para testar sem rede.
#[derive(Debug)]
pub struct HarnessHandler<F> {
    runs: Mutex<HashMap<String, Slot<F>>>,
    fetcher: Shared<F>,
    vault: Arc<Vault>,
    runs_db: PathBuf,
}

impl<F> HarnessHandler<F> {
    /// Cria o handler. `runs_db` é o arquivo SQLite com o log de eventos das pesquisas.
    #[must_use]
    pub fn new(vault: Arc<Vault>, fetcher: F, runs_db: PathBuf) -> Self {
        Self {
            runs: Mutex::new(HashMap::new()),
            fetcher: Shared(Arc::new(fetcher)),
            vault,
            runs_db,
        }
    }

    fn lock_runs(&self) -> Result<MutexGuard<'_, HashMap<String, Slot<F>>>, ToolError> {
        self.runs
            .lock()
            .map_err(|_| ToolError::failed("estado corrompido"))
    }
}

fn exec_error(err: &ExecError) -> ToolError {
    ToolError::Failed(err.to_string())
}

fn config_from(args: &StartArgs) -> Result<ResearchConfig, ToolError> {
    fn bounded<T: PartialOrd + Copy>(
        name: &str,
        v: Option<T>,
        default: T,
        min: T,
        max: T,
    ) -> Result<T, ToolError> {
        match v {
            None => Ok(default),
            Some(x) if x >= min && x <= max => Ok(x),
            Some(_) => Err(ToolError::InvalidArguments(format!(
                "{name} fora do intervalo permitido"
            ))),
        }
    }
    let d = ResearchConfig::default();
    Ok(ResearchConfig {
        max_iterations: bounded(
            "max_iterations",
            args.max_iterations,
            d.max_iterations,
            1,
            10,
        )?,
        max_sources: bounded("max_sources", args.max_sources, d.max_sources, 1, 50)?,
        max_queries_per_round: bounded(
            "max_queries_per_round",
            args.max_queries_per_round,
            d.max_queries_per_round,
            1,
            10,
        )?,
        ..d
    })
}

/// Libera as pesquisas encerradas se a tabela estiver cheia; erro se continuar cheia.
fn ensure_capacity<F: Fetcher + Send + Sync + 'static>(
    runs: &mut HashMap<String, Slot<F>>,
) -> Result<(), ToolError> {
    if runs.len() >= MAX_RUNS {
        // Libera as já encerradas; as em andamento (ou em uso agora) ficam.
        runs.retain(|_, slot| {
            slot.try_lock().map_or(true, |d| {
                !matches!(d.state().phase, Phase::Done | Phase::Failed { .. })
            })
        });
    }
    if runs.len() >= MAX_RUNS {
        return Err(ToolError::Failed(format!(
            "too many active runs (max {MAX_RUNS})"
        )));
    }
    Ok(())
}

impl<F: Fetcher + Send + Sync + 'static> HarnessHandler<F> {
    /// Abre (ou retoma, reaplicando o log) o driver da pesquisa `run_id`, sem E/S na thread do
    /// runtime: o arquivo SQLite é aberto em `spawn_blocking` e o log lido por `open_async`.
    async fn open_driver(&self, run_id: &str) -> Result<Driver<F>, ToolError> {
        let path = self.runs_db.clone();
        let store = tokio::task::spawn_blocking(move || RunStore::open(&path))
            .await
            .map_err(|e| ToolError::Failed(format!("abertura do log interrompida: {e}")))?
            .map_err(ToolError::failed)?;
        HarnessDriver::open_async(
            run_id,
            store,
            self.fetcher.clone(),
            VaultPersister::new(Arc::clone(&self.vault)),
        )
        .await
        .map_err(|e| exec_error(&e))
    }

    /// Pesquisa já conhecida pelo processo ou **retomada do log**; `Unknown` se nunca existiu.
    async fn slot(&self, run_id: &str) -> Result<Slot<F>, ToolError> {
        let known = self.lock_runs()?.get(run_id).cloned();
        if let Some(slot) = known {
            return Ok(slot);
        }
        let unknown = || ToolError::Failed(format!("Unknown run_id {run_id:?}"));
        Uuid::parse_str(run_id).map_err(|_| unknown())?;
        let driver = self.open_driver(run_id).await?;
        if driver.state().phase == Phase::Idle {
            return Err(unknown()); // sem nenhum evento: nunca foi iniciada
        }
        let slot: Slot<F> = Arc::new(tokio::sync::Mutex::new(driver));
        // Se outra chamada retomou ao mesmo tempo, fica a primeira (um driver por pesquisa).
        Ok(Arc::clone(
            self.lock_runs()?.entry(run_id.to_owned()).or_insert(slot),
        ))
    }

    /// Nova pesquisa. A capacidade é checada antes de abrir o log (sem segurar o lock da tabela
    /// durante a E/S) e de novo na inserção, porque outra chamada pode ter ocupado a vaga.
    async fn new_slot(&self) -> Result<(String, Slot<F>), ToolError> {
        ensure_capacity(&mut *self.lock_runs()?)?;
        let run_id = Uuid::new_v4().to_string();
        let driver = self.open_driver(&run_id).await?;
        let slot: Slot<F> = Arc::new(tokio::sync::Mutex::new(driver));
        let mut runs = self.lock_runs()?;
        ensure_capacity(&mut runs)?;
        runs.insert(run_id.clone(), Arc::clone(&slot));
        Ok((run_id, slot))
    }
}

fn reply(run_id: &str, status: &Status) -> Result<ToolOutput, ToolError> {
    ToolOutput::json(&json!({"run_id": run_id, "state": status}))
}

impl<F: Fetcher + Send + Sync + 'static> ToolHandler for HarnessHandler<F> {
    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        match name {
            "research_start" => {
                let a: StartArgs = parse_args(args)?;
                let cfg = config_from(&a)?;
                let (run_id, slot) = self.new_slot().await?;
                let status = slot
                    .lock()
                    .await
                    .start(&a.question, cfg, Utc::now())
                    .await
                    .map_err(|e| exec_error(&e))?;
                reply(&run_id, &status)
            }
            "research_next" => {
                let a: RunArgs = parse_args(args)?;
                let slot = self.slot(&a.run_id).await?;
                let status = slot
                    .lock()
                    .await
                    .status()
                    .await
                    .map_err(|e| exec_error(&e))?;
                reply(&a.run_id, &status)
            }
            "research_submit" => {
                let a: SubmitArgs = parse_args(args)?;
                let submission: Submission = serde_json::from_value(a.submission)
                    .map_err(|e| ToolError::InvalidArguments(format!("submission: {e}")))?;
                let slot = self.slot(&a.run_id).await?;
                let status = slot
                    .lock()
                    .await
                    .submit(submission)
                    .await
                    .map_err(|e| exec_error(&e))?;
                reply(&a.run_id, &status)
            }
            other => Ok(ToolOutput::text(format!("Unknown tool: {other}"))),
        }
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Monta o servidor a partir de uma configuração.
///
/// # Errors
///
/// Falhas de diretório, banco ou cliente HTTP.
pub fn build(config: &ChiekoConfig) -> Result<Server<HarnessHandler<HttpFetcher>>, BoxError> {
    config.ensure_dirs()?;
    let vault = Arc::new(Vault::open(&config.vault_path, &config.db_path)?);
    let fetcher = HttpFetcher::new(FetchPolicy {
        allow_private_hosts: config.allow_private_hosts,
        user_agent: "Chieko-Research-Bot/0.1".to_owned(),
        ..FetchPolicy::default()
    })?;
    let runs_db = config.db_path.with_file_name("harness-runs.db");
    Ok(
        Server::new(INFO, TOOLS, HarnessHandler::new(vault, fetcher, runs_db))
            .read_only(config.read_only),
    )
}

/// [`build`] com a configuração do ambiente.
///
/// # Errors
///
/// Configuração inválida ou falha de [`build`].
pub fn build_from_env() -> Result<Server<HarnessHandler<HttpFetcher>>, BoxError> {
    build(&ChiekoConfig::from_env()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kit_web_fetch::ContentKind;

    struct Fake;

    impl Fetcher for Fake {
        fn fetch(
            &self,
            url: &str,
        ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
            let url = url::Url::parse(url);
            async move {
                let url = url.map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
                Ok(Fetched {
                    url,
                    kind: ContentKind::Html,
                    body: "<title>Fonte</title><main>texto da fonte</main>".into(),
                })
            }
        }
    }

    fn handler() -> (tempfile::TempDir, Arc<Vault>, HarnessHandler<Fake>) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::open(&dir.path().join("v"), &dir.path().join("d.db")).unwrap());
        let h = HarnessHandler::new(Arc::clone(&vault), Fake, dir.path().join("runs.db"));
        (dir, vault, h)
    }

    /// "Reinício do servidor": handler novo sobre o MESMO cofre e o MESMO arquivo de log.
    fn restarted(dir: &tempfile::TempDir, vault: &Arc<Vault>) -> HarnessHandler<Fake> {
        HarnessHandler::new(Arc::clone(vault), Fake, dir.path().join("runs.db"))
    }

    #[tokio::test]
    async fn a_run_survives_a_server_restart_with_the_same_task_ids() {
        let (dir, vault, h1) = handler();
        let started = call(
            &h1,
            "research_start",
            json!({"question": "Como funciona X?"}),
        )
        .await
        .unwrap();
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        let search = first_task(&started);
        let gap = call(
            &h1,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "search", "task_id": search["task_id"],
                "hits": [{"url": "https://a.example/1"}]}}),
        )
        .await
        .unwrap();
        let gap_task = first_task(&gap);
        drop(h1);

        // Processo novo: não conhece o run_id, mas o log em SQLite conhece.
        let h2 = restarted(&dir, &vault);
        let resumed = call(&h2, "research_next", json!({"run_id": run_id}))
            .await
            .unwrap();
        assert_eq!(
            first_task(&resumed),
            gap_task,
            "mesma tarefa, mesmo task_id"
        );

        // ...e a pesquisa continua até o fim no processo novo.
        let synth = call(
            &h2,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "llm", "task_id": gap_task["task_id"], "output": {"need_more": false}}}),
        )
        .await
        .unwrap();
        let done = call(
            &h2,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "llm", "task_id": first_task(&synth)["task_id"],
                "output": {"report": "X funciona assim [1]."}}}),
        )
        .await
        .unwrap();
        assert_eq!(done["state"]["status"], "done");
        assert_eq!(vault.list_items(0, 10).unwrap().len(), 1);

        // Um 3º processo ainda enxerga a pesquisa concluída.
        let h3 = restarted(&dir, &vault);
        let finished = call(&h3, "research_next", json!({"run_id": run_id}))
            .await
            .unwrap();
        assert_eq!(finished["state"]["status"], "done");
    }

    #[tokio::test]
    async fn unknown_run_ids_are_not_resurrected() {
        let (_d, _v, h) = handler();
        let valid_but_never_started = Uuid::new_v4().to_string();
        for id in [
            valid_but_never_started.as_str(),
            "nao-e-uuid",
            "../../etc/passwd",
        ] {
            let err = h
                .call("research_next", json!({"run_id": id}))
                .await
                .unwrap_err();
            assert!(
                matches!(err, ToolError::Failed(m) if m.contains("Unknown run_id")),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn restarted_server_rejects_a_stale_task_id_without_logging() {
        let (dir, vault, h1) = handler();
        let started = call(&h1, "research_start", json!({"question": "q"}))
            .await
            .unwrap();
        let run_id = started["run_id"].clone();
        let search = first_task(&started);
        drop(h1);

        let h2 = restarted(&dir, &vault);
        let err = h2
            .call(
                "research_submit",
                json!({"run_id": run_id, "submission": {"kind": "error", "task_id": "velho", "error": "x"}}),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ToolError::Failed(m) if m.contains("não está em aberto")));
        let again = call(&h2, "research_next", json!({"run_id": run_id}))
            .await
            .unwrap();
        assert_eq!(first_task(&again), search, "estado intacto");
    }

    async fn call(h: &HarnessHandler<Fake>, name: &str, args: Value) -> Result<Value, ToolError> {
        let out = h.call(name, args).await?;
        Ok(serde_json::from_str(out.as_str()).unwrap())
    }

    fn first_task(v: &Value) -> Value {
        v["state"]["tasks"][0].clone()
    }

    #[test]
    fn tool_table_is_valid_and_small() {
        kit_mcp::assert_tool_budget(TOOLS, 20).unwrap();
        kit_mcp::validate_tools(TOOLS).unwrap();
        assert_eq!(TOOLS.len(), 3);
        assert!(
            TOOLS.iter().all(|t| t.mutating),
            "todas gravam/buscam: bloqueadas em read-only"
        );
    }

    #[tokio::test]
    async fn agent_drives_a_whole_run_over_the_tool_interface() {
        let (_d, vault, h) = handler();
        let started = call(
            &h,
            "research_start",
            json!({"question": "Como funciona X?"}),
        )
        .await
        .unwrap();
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        let search = first_task(&started);
        assert_eq!(search["kind"], "search");
        assert_eq!(search["query"], "Como funciona X?");

        // idempotente: research_next devolve a mesma tarefa
        let again = call(&h, "research_next", json!({"run_id": run_id}))
            .await
            .unwrap();
        assert_eq!(first_task(&again), search);

        let gap = call(
            &h,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "search", "task_id": search["task_id"],
                "hits": [{"url": "https://a.example/1", "title": "A"}]}}),
        )
        .await
        .unwrap();
        let gap_task = first_task(&gap);
        assert_eq!(gap_task["kind"], "llm");
        assert_eq!(
            gap_task["request"]["GapCheck"]["evidence"][0]["text"],
            "texto da fonte"
        );

        let synth = call(
            &h,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "llm", "task_id": gap_task["task_id"], "output": {"need_more": false}}}),
        )
        .await
        .unwrap();
        let synth_task = first_task(&synth);
        assert!(synth_task["request"].get("Synthesize").is_some());

        let done = call(
            &h,
            "research_submit",
            json!({"run_id": run_id, "submission": {
                "kind": "llm", "task_id": synth_task["task_id"], "output": {"report": "X funciona assim [1]."}}}),
        )
        .await
        .unwrap();
        assert_eq!(done["state"]["status"], "done");
        assert_eq!(done["state"]["report"], "X funciona assim [1].");

        let items = vault.list_items(0, 10).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].content.contains("## Sources"));
    }

    #[tokio::test]
    async fn bad_inputs_are_tool_errors_not_panics() {
        let (_d, _v, h) = handler();
        let unknown = h
            .call("research_next", json!({"run_id": "nao-existe"}))
            .await
            .unwrap_err();
        assert!(matches!(unknown, ToolError::Failed(m) if m.contains("Unknown run_id")));

        for bad in [
            json!({"question": "q", "max_iterations": 0}),
            json!({"question": "q", "max_sources": 51}),
        ] {
            assert!(matches!(
                h.call("research_start", bad).await,
                Err(ToolError::InvalidArguments(_))
            ));
        }
        assert!(matches!(
            h.call("research_start", json!({"question": "   "})).await,
            Err(ToolError::Failed(_))
        ));

        let started = call(&h, "research_start", json!({"question": "q"}))
            .await
            .unwrap();
        let run_id = started["run_id"].clone();
        assert!(matches!(
            h.call(
                "research_submit",
                json!({"run_id": run_id, "submission": {"kind": "nope", "task_id": "x"}})
            )
            .await,
            Err(ToolError::InvalidArguments(_))
        ));
        let stale = h
            .call("research_submit", json!({"run_id": run_id, "submission": {"kind": "error", "task_id": "velho", "error": "x"}}))
            .await
            .unwrap_err();
        assert!(matches!(stale, ToolError::Failed(m) if m.contains("não está em aberto")));
    }

    #[tokio::test]
    async fn read_only_mode_refuses_every_tool() {
        let (_d, _v, h) = handler();
        let server = Server::new(INFO, TOOLS, h).read_only(true);
        let reply = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                           "params":{"name":"research_start","arguments":{"question":"q"}}}))
            .await
            .unwrap();
        assert_eq!(reply["result"]["isError"], true);
    }

    #[tokio::test]
    async fn finished_runs_are_evicted_when_the_table_is_full() {
        let (_d, _v, h) = handler();
        // preenche com pesquisas que falham (Failed) e depois abre mais uma.
        for _ in 0..MAX_RUNS {
            let s = call(&h, "research_start", json!({"question": "q"}))
                .await
                .unwrap();
            let t = first_task(&s);
            // 3 erros seguidos (max_retries=2) → Failed
            let mut task_id = t["task_id"].as_str().unwrap().to_owned();
            for _ in 0..3 {
                let r = call(
                    &h,
                    "research_submit",
                    json!({"run_id": s["run_id"], "submission": {"kind": "error", "task_id": task_id, "error": "x"}}),
                )
                .await
                .unwrap();
                if let Some(next) = first_task(&r).get("task_id").and_then(Value::as_str) {
                    task_id = next.to_owned();
                }
            }
        }
        let extra = call(&h, "research_start", json!({"question": "q"})).await;
        assert!(extra.is_ok(), "runs encerradas foram liberadas");
    }
}
