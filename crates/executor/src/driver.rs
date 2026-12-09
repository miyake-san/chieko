//! Driver da [`ResearchMachine`] no modo **harness**.
//!
//! Divisão de trabalho:
//!
//! | Efeito | Quem executa |
//! |---|---|
//! | `Search`, `CallLlm` | o **harness** (usa a busca e o modelo que já tem) |
//! | `Fetch` | o executor, via [`Fetcher`] (guard SSRF, teto de bytes, só texto) |
//! | `Persist` | o executor, via [`Persister`] |
//!
//! O driver roda sozinho tudo que é do executor e para quando só resta trabalho do harness. O
//! trabalho em aberto vem de [`ResearchState::outstanding`] (derivado do estado, não do último
//! evento), então reabrir o log após uma queda devolve as mesmas tarefas com os mesmos ids.

use chieko_research::{
    Effect, Event, Phase, ResearchConfig, ResearchError, ResearchMachine, ResearchState,
};
use chrono::{DateTime, Utc};
use kit_fsm::{EventStore, FsmError, Run};
use kit_web_fetch::{ContentKind, Fetcher};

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
    run: Run<ResearchMachine, S>,
    fetcher: F,
    persister: P,
}

impl<F, P, S: EventStore> std::fmt::Debug for HarnessDriver<F, P, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessDriver")
            .field("run_id", &self.run_id)
            .field("run", &self.run)
            .finish_non_exhaustive()
    }
}

impl<F, P, S> HarnessDriver<F, P, S>
where
    F: Fetcher + Sync,
    P: Persister,
    S: EventStore,
{
    /// Abre (ou retoma, reaplicando o log) a pesquisa `run_id`.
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
        let run = Run::open(run_id.clone(), store)?;
        Ok(Self {
            run_id,
            run,
            fetcher,
            persister,
        })
    }

    /// Identificador da pesquisa.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Estado atual (somente leitura).
    #[must_use]
    pub fn state(&self) -> &ResearchState {
        self.run.state()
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
        if self.run.last_seq() > 0 {
            return Err(ExecError::AlreadyStarted);
        }
        self.run.apply(&Event::Started {
            at,
            question: question.to_owned(),
            cfg,
        })?;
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
        let state = self.run.state();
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
            .run
            .state()
            .outstanding()
            .into_iter()
            .filter(is_harness_effect)
            .find(|e| task_id(&self.run_id, self.run.state(), e) == wanted)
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
        self.run.apply(&event)?;
        self.status().await
    }

    fn next_own_effect(&self) -> Option<Effect> {
        self.run
            .state()
            .outstanding()
            .into_iter()
            .find(|e| !is_harness_effect(e))
    }

    fn harness_tasks(&self) -> Vec<Task> {
        let state = self.run.state();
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
                    Effect::Fetch { .. } | Effect::Persist(_) => None,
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
            Effect::Persist(op) => match self.persister.persist(&self.run_id, op) {
                Ok(()) => Event::Persisted,
                Err(error) => Event::EffectFailed { effect, error },
            },
            Effect::Search { .. } | Effect::CallLlm(_) => return Ok(()),
        };
        self.run.apply(&event)?;
        Ok(())
    }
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

    use chieko_research::{Hit, LlmRequest, PersistOp};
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
        let seq = d.run.last_seq();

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
        assert_eq!(d.run.last_seq(), seq, "nada foi gravado");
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
        let store = d.run.into_store();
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

    #[test]
    fn truncation_respects_char_boundaries() {
        assert_eq!(truncate_chars("ação".into(), 2), "aç");
        assert_eq!(truncate_chars("abc".into(), 10), "abc");
    }
}
