//! Driver da [`ResearchMachine`] no modo **harness**.
//!
//! Divisão de trabalho:
//!
//! | Efeito | Quem executa |
//! |---|---|
//! | `Search`, `CallLlm` | o **harness** (usa a busca e o modelo que já tem) |
//! | `Fetch` | o executor, via [`Fetcher`] (guard SSRF, teto de bytes, só texto) |
//! | `Persist` | o executor, via [`Persister`] |
//! | `ExportMemory` | o executor, via [`MemoryExportSink`] (default [`NoopMemoryExporter`]) |
//!
//! O driver roda sozinho tudo que é do executor e para quando só resta trabalho do harness. O
//! trabalho em aberto vem de [`ResearchState::outstanding`] (derivado do estado, não do último
//! evento), então reabrir o log após uma queda devolve as mesmas tarefas com os mesmos ids.

//!
//! ## E/S do log fora do runtime async
//!
//! [`EventStore`] é síncrono (SQLite). Todo `append` e o `load` de [`HarnessDriver::open_async`]
//! rodam em [`tokio::task::spawn_blocking`], então um disco lento ou um lock de outro processo
//! (até 5 s de `busy_timeout`) não congela as outras tarefas do runtime. O driver faz o
//! mesmo que `kit_fsm::Run` (reduzir → gravar → só então avançar o estado) mas guarda o estado
//! e o store separados, para poder mandar **só o store** para a thread bloqueante.
//!
//! Limites conhecidos:
//!
//! - [`HarnessDriver::open`] continua síncrono (lê o log na thread do chamador). Em contexto
//!   async prefira [`HarnessDriver::open_async`].
//! - **Cancelamento**: se o futuro de `start`/`submit`/`status` for descartado enquanto o
//!   `append` roda, o evento ainda é gravado (a tarefa bloqueante não é abortada), mas o estado
//!   em memória não avança. O próximo `append` desse driver devolve [`ExecError::LogDiverged`];
//!   reabra a pesquisa a partir do log. O mesmo vale para outro processo escrevendo no mesmo
//!   `run_id`.
//! - A gravação do relatório passa por [`Persister::persist_async`]: o [`crate::VaultPersister`]
//!   roda em `spawn_blocking`; persisters próprios rodam na thread atual, a menos que sejam
//!   envolvidos em [`crate::OffThread`].

use std::sync::{Arc, Mutex};

use chieko_research::{
    Effect, Event, Phase, ResearchConfig, ResearchError, ResearchMachine, ResearchState,
};
use chrono::{DateTime, Utc};
use kit_fsm::{EventStore, FsmError, Machine, Seq, StoreError};
use kit_web_fetch::{ContentKind, Fetcher};

use crate::export::{MemoryExportSink, NoopMemoryExporter};
use crate::persist::Persister;
use crate::task::{Status, Submission, Task, task_id};

/// Teto de texto guardado por fonte no log de eventos (em caracteres).
pub const MAX_EVIDENCE_CHARS: usize = 20_000;

/// Erros do driver.
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// A máquina rejeitou o evento ou o log falhou.
    #[error(transparent)]
    Machine(#[from] FsmError<ResearchError>),
    /// A tarefa bloqueante de E/S do log não terminou (panic no backend ou runtime encerrando).
    #[error("E/S do log interrompida: {0}")]
    Blocking(String),
    /// O log tem eventos que este driver não conhece (outro processo escreveu no mesmo `run_id`
    /// ou um `append` anterior foi cancelado). O estado em memória está defasado: reabra.
    #[error("log divergente: esperava gravar o evento #{expected}, o store numerou #{stored}")]
    LogDiverged {
        /// Posição que o driver esperava.
        expected: Seq,
        /// Posição que o store atribuiu.
        stored: Seq,
    },
    /// A tarefa não está em aberto (já respondida, de tentativa anterior ou inventada).
    #[error("tarefa {0:?} não está em aberto (já respondida ou obsoleta)")]
    StaleTask(String),
    /// O tipo da submissão não combina com a tarefa.
    #[error("a submissão {submitted} não responde a uma tarefa {expected}")]
    WrongKind {
        /// Tipo enviado.
        submitted: &'static str,
        /// Tipo esperado.
        expected: &'static str,
    },
    /// `start` em uma pesquisa que já começou.
    #[error("a pesquisa já foi iniciada")]
    AlreadyStarted,
    /// Operação antes de `start`.
    #[error("a pesquisa ainda não foi iniciada")]
    NotStarted,
}

/// Dirige uma execução da [`ResearchMachine`].
pub struct HarnessDriver<F, P, S: EventStore> {
    run_id: String,
    /// Estado derivado do log (só avança depois de o evento estar gravado).
    state: ResearchState,
    /// Posição do último evento aplicado (0 = log vazio).
    last_seq: Seq,
    /// Atrás de `Arc<Mutex<_>>` para poder ir para `spawn_blocking` sem mover o driver.
    store: Arc<Mutex<S>>,
    fetcher: F,
    persister: P,
    /// Porta de exportação de memória (ADR-015). Trait object: os parâmetros genéricos do driver
    /// não mudam, então `chieko-mcp-harness` compila sem alteração.
    exporter: Arc<dyn MemoryExportSink>,
    /// Relógio do executor (o reducer nunca lê o relógio). Injetável para testes determinísticos;
    /// o instante escolhido é gravado no log (`Persisted.at`), então replay é fiel.
    clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

fn system_clock() -> Arc<dyn Fn() -> DateTime<Utc> + Send + Sync> {
    Arc::new(Utc::now)
}

impl<F, P, S: EventStore> std::fmt::Debug for HarnessDriver<F, P, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessDriver")
            .field("run_id", &self.run_id)
            .field("last_seq", &self.last_seq)
            .field("phase", &self.state.phase)
            .finish_non_exhaustive()
    }
}

impl<F, P, S> HarnessDriver<F, P, S>
where
    F: Fetcher + Sync,
    P: Persister,
    S: EventStore + Send + 'static,
{
    /// Abre (ou retoma, reaplicando o log) a pesquisa `run_id`.
    ///
    /// Lê o log **na thread do chamador** (bloqueante). Em contexto async use
    /// [`HarnessDriver::open_async`].
    ///
    /// # Errors
    ///
    /// O log não pôde ser lido ou contém uma transição inválida.
    pub fn open(
        run_id: impl Into<String>,
        store: S,
        fetcher: F,
        persister: P,
    ) -> Result<Self, ExecError> {
        let run_id = run_id.into();
        let log = store.load(&run_id).map_err(store_error)?;
        Self::from_log(run_id, store, log, fetcher, persister)
    }

    /// Como [`HarnessDriver::open`], mas a leitura do log roda em `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// Os de [`HarnessDriver::open`], mais [`ExecError::Blocking`] se a tarefa bloqueante falhar.
    pub async fn open_async(
        run_id: impl Into<String>,
        store: S,
        fetcher: F,
        persister: P,
    ) -> Result<Self, ExecError> {
        let run_id = run_id.into();
        let id = run_id.clone();
        let (store, log) = tokio::task::spawn_blocking(move || {
            let log = store.load(&id);
            (store, log)
        })
        .await
        .map_err(|e| ExecError::Blocking(e.to_string()))?;
        Self::from_log(run_id, store, log.map_err(store_error)?, fetcher, persister)
    }

    fn from_log(
        run_id: String,
        store: S,
        log: Vec<(Seq, serde_json::Value)>,
        fetcher: F,
        persister: P,
    ) -> Result<Self, ExecError> {
        let mut state = ResearchMachine::initial();
        let mut last_seq = 0;
        for (seq, raw) in log {
            let event: Event = serde_json::from_value(raw)
                .map_err(StoreError::from)
                .map_err(store_error)?;
            let (next, _effects) = ResearchMachine::reduce(&state, &event)
                .map_err(|source| FsmError::Reducer { seq, source })?;
            state = next;
            last_seq = seq;
        }
        Ok(Self {
            run_id,
            state,
            last_seq,
            store: Arc::new(Mutex::new(store)),
            fetcher,
            persister,
            exporter: Arc::new(NoopMemoryExporter),
            clock: system_clock(),
        })
    }

    /// Valida `event` contra o estado, grava-o (em `spawn_blocking`) e só então avança o estado.
    /// O log nunca recebe uma transição que o reducer recusou.
    async fn apply(&mut self, event: &Event) -> Result<(), ExecError> {
        let expected = self.last_seq + 1;
        let (next, _effects) =
            ResearchMachine::reduce(&self.state, event).map_err(|source| FsmError::Reducer {
                seq: expected,
                source,
            })?;
        let payload = serde_json::to_value(event)
            .map_err(StoreError::from)
            .map_err(store_error)?;

        let store = Arc::clone(&self.store);
        let run_id = self.run_id.clone();
        let stored = tokio::task::spawn_blocking(move || {
            // Envenenado = um append anterior entrou em panic no backend: recusa, não propaga.
            let mut guard = store
                .lock()
                .map_err(|_| StoreError::Backend("mutex do event store envenenado".to_owned()))?;
            guard.append(&run_id, &payload)
        })
        .await
        .map_err(|e| ExecError::Blocking(e.to_string()))?
        .map_err(store_error)?;

        if stored != expected {
            return Err(ExecError::LogDiverged { expected, stored });
        }
        self.state = next;
        self.last_seq = stored;
        Ok(())
    }

    /// Liga a exportação de memória (ADR-015). Sem chamar isto, [`NoopMemoryExporter`] mantém o
    /// comportamento anterior: nada é escrito e a pesquisa vai a `Phase::Done`.
    #[must_use]
    pub fn with_memory_exporter<E: MemoryExportSink + 'static>(mut self, exporter: E) -> Self {
        self.exporter = Arc::new(exporter);
        self
    }

    /// Injeta o relógio do executor (o padrão é `Utc::now`). O instante escolhido entra no log.
    #[must_use]
    pub fn with_clock<C>(mut self, clock: C) -> Self
    where
        C: Fn() -> DateTime<Utc> + Send + Sync + 'static,
    {
        self.clock = Arc::new(clock);
        self
    }

    /// Identificador da pesquisa.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Estado atual (somente leitura).
    #[must_use]
    pub fn state(&self) -> &ResearchState {
        &self.state
    }

    /// Inicia a pesquisa. `at` é o relógio (entra no log; o reducer não lê o relógio).
    ///
    /// # Errors
    ///
    /// [`ExecError::AlreadyStarted`], entrada inválida ou falha do log.
    pub async fn start(
        &mut self,
        question: &str,
        cfg: ResearchConfig,
        at: DateTime<Utc>,
    ) -> Result<Status, ExecError> {
        if self.last_seq > 0 {
            return Err(ExecError::AlreadyStarted);
        }
        self.apply(&Event::Started {
            at,
            question: question.to_owned(),
            cfg,
        })
        .await?;
        self.status().await
    }

    /// Executa o que for do executor (fetch, persistência) e devolve a situação.
    ///
    /// É idempotente: chamar de novo sem submissões devolve as mesmas tarefas.
    ///
    /// # Errors
    ///
    /// [`ExecError::NotStarted`] ou falha da máquina/log.
    pub async fn status(&mut self) -> Result<Status, ExecError> {
        while let Some(effect) = self.next_own_effect() {
            self.run_own(effect).await?;
        }
        let state = &self.state;
        match &state.phase {
            Phase::Idle => Err(ExecError::NotStarted),
            Phase::Done => Ok(Status::Done {
                report: state.report.clone().unwrap_or_default(),
            }),
            Phase::Failed { reason } => Ok(Status::Failed {
                reason: reason.clone(),
            }),
            _ => Ok(Status::Waiting {
                tasks: self.harness_tasks(),
            }),
        }
    }

    /// Aplica a resposta do harness a uma tarefa em aberto e avança.
    ///
    /// Submissão repetida ou de tentativa anterior → [`ExecError::StaleTask`], **sem** gravar nada.
    ///
    /// # Errors
    ///
    /// [`ExecError::StaleTask`], [`ExecError::WrongKind`] ou falha da máquina/log.
    pub async fn submit(&mut self, submission: Submission) -> Result<Status, ExecError> {
        let wanted = submission.task_id();
        let effect = self
            .state
            .outstanding()
            .into_iter()
            .filter(is_harness_effect)
            .find(|e| task_id(&self.run_id, &self.state, e) == wanted)
            .ok_or_else(|| ExecError::StaleTask(wanted.to_owned()))?;

        let event = match (submission, &effect) {
            (Submission::Search { hits, .. }, Effect::Search { query }) => Event::SearchReturned {
                query: query.clone(),
                hits,
            },
            (Submission::Llm { output, .. }, Effect::CallLlm(_)) => Event::LlmReplied { output },
            (Submission::Error { error, .. }, _) => Event::EffectFailed {
                effect: effect.clone(),
                error,
            },
            (Submission::Search { .. }, _) => {
                return Err(ExecError::WrongKind {
                    submitted: "search",
                    expected: "llm",
                });
            }
            (Submission::Llm { .. }, _) => {
                return Err(ExecError::WrongKind {
                    submitted: "llm",
                    expected: "search",
                });
            }
        };
        self.apply(&event).await?;
        self.status().await
    }

    fn next_own_effect(&self) -> Option<Effect> {
        self.state
            .outstanding()
            .into_iter()
            .find(|e| !is_harness_effect(e))
    }

    fn harness_tasks(&self) -> Vec<Task> {
        let state = &self.state;
        state
            .outstanding()
            .into_iter()
            .filter_map(|effect| {
                let id = task_id(&self.run_id, state, &effect);
                match effect {
                    Effect::Search { query } => Some(Task::Search { task_id: id, query }),
                    Effect::CallLlm(request) => Some(Task::Llm {
                        task_id: id,
                        request,
                    }),
                    Effect::Fetch { .. } | Effect::Persist(_) | Effect::ExportMemory(_) => None,
                }
            })
            .collect()
    }

    async fn run_own(&mut self, effect: Effect) -> Result<(), ExecError> {
        let event = match &effect {
            Effect::Fetch { url } => match self.fetcher.fetch(url).await {
                Ok(page) => {
                    let (title, text) = match page.kind {
                        ContentKind::Html => {
                            let extracted = page.extract();
                            (
                                Some(extracted.title).filter(|t| !t.is_empty()),
                                extracted.text,
                            )
                        }
                        ContentKind::Text => (None, page.body),
                    };
                    Event::Fetched {
                        url: url.clone(),
                        title,
                        text: truncate_chars(text, MAX_EVIDENCE_CHARS),
                    }
                }
                Err(err) => Event::EffectFailed {
                    effect,
                    error: err.to_string(),
                },
            },
            Effect::Persist(op) => match self.persister.persist_async(&self.run_id, op).await {
                Ok(()) => Event::Persisted { at: (self.clock)() },
                Err(error) => Event::EffectFailed { effect, error },
            },
            // Efeito de exportação: nunca apaga o que o `Persister` já gravou; uma falha aqui
            // vira `EffectFailed` e a máquina decide retry/não-fatal.
            Effect::ExportMemory(op) => {
                let exporter = Arc::clone(&self.exporter);
                match exporter.export_boxed(&self.run_id, op).await {
                    Ok(report) => Event::MemoryExported {
                        files: report.files,
                        written: report.written,
                        projection_sha256: report.projection_sha256,
                    },
                    Err(error) => Event::EffectFailed { effect, error },
                }
            }
            Effect::Search { .. } | Effect::CallLlm(_) => return Ok(()),
        };
        self.apply(&event).await
    }
}

fn store_error(err: StoreError) -> ExecError {
    ExecError::Machine(FsmError::Store(err))
}

fn is_harness_effect(effect: &Effect) -> bool {
    matches!(effect, Effect::Search { .. } | Effect::CallLlm(_))
}

fn truncate_chars(text: String, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => text[..cut].to_owned(),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chieko_research::{ExportOp, Hit, LlmRequest, PersistOp};
    use kit_fsm::MemoryStore;
    use kit_web_fetch::{FetchError, Fetched};
    use serde_json::json;

    use super::*;

    /// Fetcher falso: URL → página; URL ausente → falha. Conta as chamadas.
    #[derive(Default)]
    struct FakeFetcher {
        pages: HashMap<String, &'static str>,
        calls: AtomicUsize,
    }

    impl FakeFetcher {
        fn with(pages: &[(&str, &'static str)]) -> Self {
            Self {
                pages: pages.iter().map(|(u, b)| ((*u).to_owned(), *b)).collect(),
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Fetcher for FakeFetcher {
        fn fetch(
            &self,
            url: &str,
        ) -> impl std::future::Future<Output = Result<Fetched, FetchError>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let result = match (self.pages.get(url), url::Url::parse(url)) {
                (Some(body), Ok(url)) => Ok(Fetched {
                    url,
                    kind: ContentKind::Html,
                    body: (*body).to_owned(),
                }),
                _ => Err(FetchError::InvalidUrl(format!("sem página para {url}"))),
            };
            async move { result }
        }
    }

    /// Persister que registra o que recebeu; as `fail_first` primeiras chamadas falham.
    #[derive(Default)]
    struct Recorder {
        saved: Mutex<Vec<PersistOp>>,
        fail_first: AtomicUsize,
    }

    impl Persister for &Recorder {
        fn persist(&self, _run_id: &str, op: &PersistOp) -> Result<(), String> {
            if self.fail_first.load(Ordering::SeqCst) > 0 {
                self.fail_first.fetch_sub(1, Ordering::SeqCst);
                return Err("disco cheio".into());
            }
            self.saved.lock().unwrap().push(op.clone());
            Ok(())
        }
    }

    fn at() -> DateTime<Utc> {
        "2026-12-09T12:00:00Z".parse().unwrap()
    }

    const PAGE_A: &str = "<title>A</title><main>conteúdo A</main>";
    const PAGE_B: &str = "<title>B</title><main>conteúdo B</main>";

    fn fetcher() -> FakeFetcher {
        FakeFetcher::with(&[
            ("https://a.example/1", PAGE_A),
            ("https://b.example/2", PAGE_B),
        ])
    }

    fn driver(
        fetcher: FakeFetcher,
        rec: &Recorder,
    ) -> HarnessDriver<FakeFetcher, &Recorder, MemoryStore> {
        HarnessDriver::open("run-1", MemoryStore::default(), fetcher, rec).unwrap()
    }

    fn only_task(status: &Status) -> Task {
        match status {
            Status::Waiting { tasks } if tasks.len() == 1 => tasks[0].clone(),
            other => panic!("esperava 1 tarefa, veio {other:?}"),
        }
    }

    fn search_reply(task: &Task, urls: &[&str]) -> Submission {
        Submission::Search {
            task_id: task.task_id().to_owned(),
            hits: urls
                .iter()
                .map(|u| Hit {
                    url: (*u).to_owned(),
                    title: None,
                })
                .collect(),
        }
    }

    fn llm_reply(task: &Task, output: serde_json::Value) -> Submission {
        Submission::Llm {
            task_id: task.task_id().to_owned(),
            output,
        }
    }

    #[tokio::test]
    async fn full_run_harness_does_search_and_llm_executor_does_fetch_and_persist() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);

        let status = d
            .start("Como funciona X?", ResearchConfig::default(), at())
            .await
            .unwrap();
        let search = only_task(&status);
        assert!(matches!(&search, Task::Search { query, .. } if query == "Como funciona X?"));

        // O harness devolve URLs; o executor lê as duas páginas sozinho.
        let status = d
            .submit(search_reply(
                &search,
                &["https://b.example/2", "https://a.example/1"],
            ))
            .await
            .unwrap();
        assert_eq!(d.fetcher.calls.load(Ordering::SeqCst), 2);
        let gap = only_task(&status);
        let Task::Llm {
            request: LlmRequest::GapCheck { evidence, .. },
            ..
        } = &gap
        else {
            panic!("esperava GapCheck, veio {gap:?}");
        };
        assert_eq!(evidence.len(), 2);

        let status = d
            .submit(llm_reply(&gap, json!({"need_more": false})))
            .await
            .unwrap();
        let synth = only_task(&status);
        assert!(matches!(
            &synth,
            Task::Llm {
                request: LlmRequest::Synthesize { .. },
                ..
            }
        ));

        let status = d
            .submit(llm_reply(
                &synth,
                json!({"report": "X funciona assim [1][2]."}),
            ))
            .await
            .unwrap();
        assert_eq!(
            status,
            Status::Done {
                report: "X funciona assim [1][2].".into()
            }
        );
        let saved = rec.saved.lock().unwrap();
        assert_eq!(saved.len(), 1, "persistido exatamente uma vez");
        assert_eq!(saved[0].started_at, at());
    }

    #[tokio::test]
    async fn duplicate_or_unknown_submissions_are_rejected_and_not_logged() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());

        d.submit(search_reply(&search, &["https://a.example/1"]))
            .await
            .unwrap();
        let seq = d.last_seq;

        let dup = d
            .submit(search_reply(&search, &["https://a.example/1"]))
            .await
            .unwrap_err();
        assert!(matches!(dup, ExecError::StaleTask(_)));
        let ghost = d
            .submit(Submission::Llm {
                task_id: "inventado".into(),
                output: json!({}),
            })
            .await
            .unwrap_err();
        assert!(matches!(ghost, ExecError::StaleTask(_)));
        assert_eq!(d.last_seq, seq, "nada foi gravado");
    }

    #[tokio::test]
    async fn wrong_kind_is_rejected() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let err = d
            .submit(llm_reply(&search, json!({"need_more": false})))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            ExecError::WrongKind {
                submitted: "llm",
                ..
            }
        ));
    }

    #[tokio::test]
    async fn status_is_idempotent_and_reopening_the_log_returns_the_same_task_ids() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );

        assert_eq!(d.status().await.unwrap(), d.status().await.unwrap());
        let calls_before = d.fetcher.calls.load(Ordering::SeqCst);

        // "queda do processo": reabre só a partir do log.
        let store = d.into_store();
        let mut reopened = HarnessDriver::open("run-1", store, fetcher(), &rec).unwrap();
        assert_eq!(only_task(&reopened.status().await.unwrap()), gap);
        assert_eq!(
            reopened.fetcher.calls.load(Ordering::SeqCst),
            0,
            "não relê páginas já lidas"
        );
        assert_eq!(calls_before, 1);
    }

    #[tokio::test]
    async fn failing_fetch_is_retried_then_dropped_without_sinking_the_run() {
        let rec = Recorder::default();
        let cfg = ResearchConfig {
            max_retries: 2,
            ..ResearchConfig::default()
        };
        // b.example não existe no fetcher falso: sempre falha.
        let mut d = driver(FakeFetcher::with(&[("https://a.example/1", PAGE_A)]), &rec);
        let search = only_task(&d.start("q", cfg, at()).await.unwrap());
        let status = d
            .submit(search_reply(
                &search,
                &["https://a.example/1", "https://b.example/2"],
            ))
            .await
            .unwrap();
        assert!(matches!(
            only_task(&status),
            Task::Llm {
                request: LlmRequest::GapCheck { .. },
                ..
            }
        ));
        assert_eq!(d.state().evidence.len(), 1);
        // a.example: 1 chamada; b.example: 1 + 2 retries.
        assert_eq!(d.fetcher.calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn harness_error_gets_a_new_task_id_and_eventually_fails_the_run() {
        let rec = Recorder::default();
        let cfg = ResearchConfig {
            max_retries: 1,
            ..ResearchConfig::default()
        };
        let mut d = driver(fetcher(), &rec);
        let first = only_task(&d.start("q", cfg, at()).await.unwrap());

        let status = d
            .submit(Submission::Error {
                task_id: first.task_id().to_owned(),
                error: "sem rede".into(),
            })
            .await
            .unwrap();
        let retry = only_task(&status);
        assert_ne!(retry.task_id(), first.task_id(), "nova tentativa, novo id");
        // a resposta atrasada da tentativa antiga é recusada.
        assert!(matches!(
            d.submit(search_reply(&first, &["https://a.example/1"]))
                .await,
            Err(ExecError::StaleTask(_))
        ));

        let status = d
            .submit(Submission::Error {
                task_id: retry.task_id().to_owned(),
                error: "sem rede".into(),
            })
            .await
            .unwrap();
        assert!(matches!(status, Status::Failed { reason } if reason.contains("evidência")));
    }

    #[tokio::test]
    async fn invalid_llm_output_is_retried_with_a_fresh_task() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );

        let retry = only_task(
            &d.submit(llm_reply(&gap, json!({"nada": true})))
                .await
                .unwrap(),
        );
        assert_ne!(retry.task_id(), gap.task_id());
        assert!(matches!(
            retry,
            Task::Llm {
                request: LlmRequest::GapCheck { .. },
                ..
            }
        ));
    }

    #[tokio::test]
    async fn persist_failure_is_retried_by_the_executor_itself() {
        let rec = Recorder::default();
        rec.fail_first.store(1, Ordering::SeqCst);
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );
        let synth = only_task(
            &d.submit(llm_reply(&gap, json!({"need_more": false})))
                .await
                .unwrap(),
        );
        let status = d
            .submit(llm_reply(&synth, json!({"report": "ok [1]"})))
            .await
            .unwrap();
        assert!(matches!(status, Status::Done { .. }));
        assert_eq!(
            rec.saved.lock().unwrap().len(),
            1,
            "1ª tentativa falhou, 2ª gravou"
        );
    }

    #[tokio::test]
    async fn start_twice_and_status_before_start_are_errors() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        assert!(matches!(d.status().await, Err(ExecError::NotStarted)));
        d.start("q", ResearchConfig::default(), at()).await.unwrap();
        assert!(matches!(
            d.start("q", ResearchConfig::default(), at()).await,
            Err(ExecError::AlreadyStarted)
        ));
    }

    // ------------------------------------------------------------ E/S do log fora do runtime

    impl<F, P, S: EventStore> HarnessDriver<F, P, S> {
        /// Devolve o store (testes): falha se ainda houver outra referência.
        fn into_store(self) -> S {
            let mutex = Arc::try_unwrap(self.store).ok().unwrap();
            mutex.into_inner().unwrap()
        }
    }

    /// Registra em que thread cada operação do store rodou.
    #[derive(Default)]
    struct ThreadStore {
        inner: MemoryStore,
        appended_on: Vec<std::thread::ThreadId>,
        loaded_on: std::sync::Mutex<Vec<std::thread::ThreadId>>,
    }

    impl EventStore for ThreadStore {
        fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError> {
            self.appended_on.push(std::thread::current().id());
            self.inner.append(run, event)
        }

        fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
            self.loaded_on
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            self.inner.load(run)
        }
    }

    #[tokio::test]
    async fn event_log_io_runs_off_the_async_thread() {
        let rec = Recorder::default();
        let test_thread = std::thread::current().id();
        let mut d = HarnessDriver::open_async("run-1", ThreadStore::default(), fetcher(), &rec)
            .await
            .unwrap();
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        d.submit(search_reply(&search, &["https://a.example/1"]))
            .await
            .unwrap();

        let store = d.into_store();
        let loaded = store.loaded_on.lock().unwrap().clone();
        assert_eq!(loaded.len(), 1, "open_async lê o log uma vez");
        assert!(
            store.appended_on.len() >= 3,
            "Started + SearchReturned + Fetched, vieram {}",
            store.appended_on.len()
        );
        for id in store.appended_on.iter().chain(&loaded) {
            assert_ne!(*id, test_thread, "E/S do log rodou na thread do runtime");
        }
    }

    /// `append` lento (disco/lock de outro processo).
    struct SlowStore {
        inner: MemoryStore,
        delay: std::time::Duration,
    }

    impl EventStore for SlowStore {
        fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError> {
            std::thread::sleep(self.delay);
            self.inner.append(run, event)
        }

        fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
            self.inner.load(run)
        }
    }

    #[tokio::test]
    async fn a_slow_store_does_not_stall_other_tasks_on_the_runtime() {
        // Runtime de 1 thread (padrão de #[tokio::test]): se o append bloqueasse o loop async,
        // o "relógio" abaixo não andaria durante os 400 ms.
        let ticks = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ticks);
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });

        let rec = Recorder::default();
        let store = SlowStore {
            inner: MemoryStore::default(),
            delay: std::time::Duration::from_millis(400),
        };
        let mut d = HarnessDriver::open("run-1", store, fetcher(), &rec).unwrap();
        d.start("q", ResearchConfig::default(), at()).await.unwrap();

        let during = ticks.load(Ordering::SeqCst);
        ticker.abort();
        assert!(
            during >= 10,
            "o runtime ficou parado durante o append: só {during} ticks de 10 ms em ~400 ms"
        );
    }

    enum Failure {
        Backend,
        Panic,
    }

    struct FailingStore(Failure);

    impl EventStore for FailingStore {
        fn append(&mut self, _run: &str, _event: &serde_json::Value) -> Result<Seq, StoreError> {
            match self.0 {
                Failure::Backend => Err(StoreError::Backend("disco cheio".into())),
                Failure::Panic => panic!("backend explodiu"),
            }
        }

        fn load(&self, _run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn store_failure_is_an_error_and_the_state_does_not_advance() {
        let rec = Recorder::default();
        let mut d =
            HarnessDriver::open("run-1", FailingStore(Failure::Backend), fetcher(), &rec).unwrap();
        let err = d
            .start("q", ResearchConfig::default(), at())
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                ExecError::Machine(FsmError::Store(StoreError::Backend(m))) if m == "disco cheio"
            ),
            "{err:?}"
        );
        assert_eq!(d.state().phase, Phase::Idle);
        assert_eq!(d.last_seq, 0);
        // pode tentar de novo (o log não recebeu nada)
        assert!(d.start("q", ResearchConfig::default(), at()).await.is_err());
    }

    #[tokio::test]
    async fn a_panicking_backend_becomes_an_error_not_a_crash_and_poisons_the_store() {
        let rec = Recorder::default();
        let mut d =
            HarnessDriver::open("run-1", FailingStore(Failure::Panic), fetcher(), &rec).unwrap();
        let first = d
            .start("q", ResearchConfig::default(), at())
            .await
            .unwrap_err();
        assert!(matches!(first, ExecError::Blocking(_)), "{first:?}");

        let second = d
            .start("q", ResearchConfig::default(), at())
            .await
            .unwrap_err();
        assert!(
            matches!(
                &second,
                ExecError::Machine(FsmError::Store(StoreError::Backend(m))) if m.contains("envenenado")
            ),
            "{second:?}"
        );
        assert_eq!(d.last_seq, 0);
    }

    /// Dois drivers sobre o mesmo log (simula dois processos no mesmo `run_id`).
    #[derive(Clone, Default)]
    struct SharedLog(Arc<std::sync::Mutex<MemoryStore>>);

    impl EventStore for SharedLog {
        fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError> {
            self.0.lock().unwrap().append(run, event)
        }

        fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
            self.0.lock().unwrap().load(run)
        }
    }

    #[tokio::test]
    async fn a_second_writer_on_the_same_run_is_detected_as_log_divergence() {
        let rec_a = Recorder::default();
        let rec_b = Recorder::default();
        let log = SharedLog::default();
        let mut a = HarnessDriver::open("run-1", log.clone(), fetcher(), &rec_a).unwrap();
        let mut b = HarnessDriver::open("run-1", log.clone(), fetcher(), &rec_b).unwrap();

        a.start("q", ResearchConfig::default(), at()).await.unwrap();
        // `b` ainda acha que o log está vazio: o store numera #2 e o driver recusa continuar.
        let err = b
            .start("q", ResearchConfig::default(), at())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ExecError::LogDiverged {
                    expected: 1,
                    stored: 2
                }
            ),
            "{err:?}"
        );
        assert_eq!(b.state().phase, Phase::Idle, "estado de b não avançou");
    }

    #[tokio::test]
    async fn open_async_replays_an_existing_log_like_open() {
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );
        let store = d.into_store();

        let mut reopened = HarnessDriver::open_async("run-1", store, fetcher(), &rec)
            .await
            .unwrap();
        assert_eq!(only_task(&reopened.status().await.unwrap()), gap);
    }

    #[test]
    fn truncation_respects_char_boundaries() {
        assert_eq!(truncate_chars("ação".into(), 2), "aç");
        assert_eq!(truncate_chars("abc".into(), 10), "abc");
    }

    // ── exportação de memória (ADR-015) ──────────────────────────────────────────────────

    /// Sink que registra chamadas/threads e pode falhar nas `fail_first` primeiras vezes.
    /// `Clone` barato (compartilha o `Arc`), para poder ir para `spawn_blocking`.
    #[derive(Default, Clone)]
    struct SpyExporter(Arc<SpyInner>);

    impl std::ops::Deref for SpyExporter {
        type Target = SpyInner;

        fn deref(&self) -> &SpyInner {
            &self.0
        }
    }

    #[derive(Default)]
    struct SpyInner {
        calls: AtomicUsize,
        threads: Mutex<Vec<std::thread::ThreadId>>,
        seen: Mutex<Vec<ExportOp>>,
        fail_first: AtomicUsize,
    }

    impl crate::MemoryExportSink for SpyExporter {
        fn export(&self, _run_id: &str, op: &ExportOp) -> Result<crate::ExportReport, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.threads
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            self.seen.lock().unwrap().push(op.clone());
            if self.fail_first.load(Ordering::SeqCst) > 0 {
                self.fail_first.fetch_sub(1, Ordering::SeqCst);
                return Err("bundle travado".into());
            }
            Ok(crate::ExportReport {
                files: 3,
                written: true,
                projection_sha256: "spy-hash".into(),
            })
        }
    }

    /// Leva o fluxo harness até `Phase::Persisting` (relatório gravado, exportação pendente).
    async fn drive_until_persisted<Pe>(d: &mut HarnessDriver<FakeFetcher, Pe, MemoryStore>)
    where
        Pe: crate::Persister,
    {
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );
        let synth = only_task(
            &d.submit(llm_reply(&gap, json!({"need_more": false})))
                .await
                .unwrap(),
        );
        let status = d
            .submit(llm_reply(&synth, json!({"report": "ok [1]"})))
            .await
            .unwrap();
        // `status()` já roda o persist e, em seguida, a exportação.
        let _ = status;
    }

    #[tokio::test]
    async fn export_effect_uses_the_injected_clock_and_passes_the_report() {
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        let mut d = driver(fetcher(), &rec)
            .with_memory_exporter(spy.clone())
            .with_clock(at);

        let status = d
            .start("Como funciona X?", ResearchConfig::default(), at())
            .await
            .unwrap();
        let search = only_task(&status);
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );
        let synth = only_task(
            &d.submit(llm_reply(&gap, json!({"need_more": false})))
                .await
                .unwrap(),
        );
        let status = d
            .submit(llm_reply(&synth, json!({"report": "ok [1]"})))
            .await
            .unwrap();

        assert!(matches!(status, Status::Done { .. }));
        assert_eq!(spy.calls.load(Ordering::SeqCst), 1);
        assert_eq!(spy.seen.lock().unwrap().len(), 1);
        assert_eq!(spy.seen.lock().unwrap()[0].report, "ok [1]");
        assert_eq!(spy.seen.lock().unwrap()[0].completed_at, at());
        assert_eq!(d.state().phase, Phase::Done);
        assert!(d.state().export_error().is_none());
    }

    #[tokio::test]
    async fn custom_sink_runs_on_the_current_thread_by_default() {
        // Sem `OffThreadMediaExporter`, o sink roda na thread onde o driver é chamado.
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        let current = std::thread::current().id();
        let mut d = driver(fetcher(), &rec).with_memory_exporter(spy.clone());
        drive_until_persisted(&mut d).await;
        assert_eq!(spy.threads.lock().unwrap().as_slice(), &[current]);
    }

    #[tokio::test]
    async fn bundle_exporter_writes_files_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle");
        let rec = Recorder::default();
        let exporter = crate::BundleMemoryExporter::new(&bundle);
        let mut d = driver(fetcher(), &rec).with_memory_exporter(exporter);
        drive_until_persisted(&mut d).await;

        assert_eq!(d.state().phase, Phase::Done);
        assert!(bundle.join("index.md").exists(), "bundle OKF escrito");
        assert!(bundle.join("brief.md").exists());
        assert!(bundle.join(crate::HASH_FILE).exists());
        let first = std::fs::read_to_string(bundle.join("index.md")).unwrap();

        // Reabrir do log e repetir: a exportação já foi concluída, então nada é re-executado.
        let store = d.into_store();
        let mut reopened = HarnessDriver::open("run-1", store, fetcher(), &rec).unwrap();
        let status = reopened.status().await.unwrap();
        assert!(matches!(status, Status::Done { .. }));
        assert_eq!(
            std::fs::read_to_string(bundle.join("index.md")).unwrap(),
            first,
            "bundle não muda no replay"
        );
    }

    #[tokio::test]
    async fn bundle_exporter_skips_when_projection_hash_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let op = chieko_research::ExportOp {
            question: "q".into(),
            report: "ok [1]".into(),
            sources: Vec::new(),
            started_at: at(),
            completed_at: at(),
        };
        let exporter = crate::BundleMemoryExporter::new(dir.path().join("bundle"));

        let first = exporter.export("run-1", &op).unwrap();
        assert!(first.written);
        assert!(first.files > 0);

        let second = exporter.export("run-1", &op).unwrap();
        assert!(!second.written, "mesma projeção → skip");
        assert_eq!(second.files, 0);
        assert_eq!(second.projection_sha256, first.projection_sha256);
    }

    #[tokio::test]
    async fn without_exporter_configuration_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let rec = Recorder::default();
        let mut d = driver(fetcher(), &rec);
        drive_until_persisted(&mut d).await;

        assert_eq!(d.state().phase, Phase::Done);
        assert!(d.state().export_error().is_none());
        assert_eq!(rec.saved.lock().unwrap().len(), 1);
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert!(entries.is_empty(), "nenhum bundle criado: {entries:?}");
    }

    #[tokio::test]
    async fn export_failure_retries_then_finishes_without_losing_the_report() {
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        spy.fail_first.store(1, Ordering::SeqCst);
        let mut d = driver(fetcher(), &rec).with_memory_exporter(spy.clone());
        drive_until_persisted(&mut d).await;

        assert_eq!(d.state().phase, Phase::Done, "falha de export é não-fatal");
        assert_eq!(spy.calls.load(Ordering::SeqCst), 2, "retry limitado");
        assert!(d.state().export_error().is_none(), "2ª tentativa deu certo");
        assert_eq!(rec.saved.lock().unwrap().len(), 1, "relatório preservado");
    }

    #[tokio::test]
    async fn exhausted_export_retries_finish_done_and_keep_the_persisted_report() {
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        spy.fail_first.store(10, Ordering::SeqCst);
        let mut d = driver(fetcher(), &rec).with_memory_exporter(spy.clone());
        drive_until_persisted(&mut d).await;

        assert_eq!(d.state().phase, Phase::Done);
        assert_eq!(d.state().export_error(), Some("bundle travado"));
        assert_eq!(rec.saved.lock().unwrap().len(), 1);
        assert_eq!(d.state().report.as_deref(), Some("ok [1]"));
        assert_eq!(
            spy.calls.load(Ordering::SeqCst),
            3,
            "1 tentativa + max_retries(2) = 3"
        );
    }

    #[tokio::test]
    async fn reopen_after_persist_replays_only_the_pending_export() {
        // Log real produzido pela máquina: a gravação foi confirmada (`Persisted`) e a exportação
        // ficou pendente (o processo caiu antes de executá-la).
        let log = MemoryStore::default();
        let mut run = kit_fsm::Run::<ResearchMachine, MemoryStore>::open("run-1", log).unwrap();
        run.apply(&Event::Started {
            at: at(),
            question: "q".into(),
            cfg: ResearchConfig::default(),
        })
        .unwrap();
        run.apply(&Event::SearchReturned {
            query: "q".into(),
            hits: vec![Hit {
                url: "https://a.example/1".into(),
                title: None,
            }],
        })
        .unwrap();
        run.apply(&Event::Fetched {
            url: "https://a.example/1".into(),
            title: None,
            text: "texto".into(),
        })
        .unwrap();
        run.apply(&Event::LlmReplied {
            output: json!({"need_more": false}),
        })
        .unwrap();
        run.apply(&Event::LlmReplied {
            output: json!({"report": "ok [1]"}),
        })
        .unwrap();
        run.apply(&Event::Persisted { at: at() }).unwrap();
        assert_eq!(
            run.state().phase,
            Phase::Persisting,
            "exportação pendente após a queda"
        );

        let rec = Recorder::default();
        let spy = SpyExporter::default();
        let mut reopened = HarnessDriver::open("run-1", run.into_store(), fetcher(), &rec)
            .unwrap()
            .with_memory_exporter(spy.clone())
            .with_clock(at);
        let status = reopened.status().await.unwrap();

        assert!(matches!(status, Status::Done { .. }));
        assert_eq!(
            spy.calls.load(Ordering::SeqCst),
            1,
            "só a exportação pendente"
        );
        assert!(
            rec.saved.lock().unwrap().is_empty(),
            "o persist já concluído não é re-executado"
        );
    }

    #[tokio::test]
    async fn off_thread_exporter_runs_on_a_blocking_thread() {
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        let sink = crate::OffThreadMemoryExporter(spy.clone());
        let caller = std::thread::current().id();
        let mut d = driver(fetcher(), &rec).with_memory_exporter(sink);
        drive_until_persisted(&mut d).await;

        let threads = spy.threads.lock().unwrap().clone();
        assert_eq!(threads.len(), 1);
        assert_ne!(
            threads[0], caller,
            "exportou em spawn_blocking, não na thread async"
        );
    }

    #[tokio::test]
    async fn export_effect_is_not_a_harness_task() {
        let rec = Recorder::default();
        let spy = SpyExporter::default();
        let mut d = driver(fetcher(), &rec).with_memory_exporter(spy.clone());
        let search = only_task(&d.start("q", ResearchConfig::default(), at()).await.unwrap());
        let gap = only_task(
            &d.submit(search_reply(&search, &["https://a.example/1"]))
                .await
                .unwrap(),
        );
        let synth = only_task(
            &d.submit(llm_reply(&gap, json!({"need_more": false})))
                .await
                .unwrap(),
        );
        // Antes de submeter a síntese, a exportação ainda não existe; depois, ela roda sozinha e
        // nunca aparece como `Task` para o harness.
        let status = d
            .submit(llm_reply(&synth, json!({"report": "ok [1]"})))
            .await
            .unwrap();
        assert!(matches!(status, Status::Done { .. }));
        assert_eq!(spy.calls.load(Ordering::SeqCst), 1);
    }
}
