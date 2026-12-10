//! Máquina de estados **determinística** do fluxo de pesquisa.
//!
//! Implementa (de forma reduzida) a §3.2 de `docs/research/ldr-rust-fsm-byok-vs-tool-classificador.md`:
//!
//! ```text
//! Idle → Searching{iter} → Fetching{iter} → Assessing{iter} ─┬→ Searching{iter+1}
//!                                                            └→ Synthesizing → Persisting
//!                                                              → ExportMemory → Done
//!                                                                  (qualquer estado) → Failed
//! ```
//!
//! - O reducer é puro (sem I/O, relógio ou RNG): tudo que é externo (busca, download, LLM, disco)
//!   sai como [`Effect`] e volta como [`Event`], gravado no log do [`kit_fsm::Run`].
//! - **A LLM nunca escolhe a transição**: ela devolve *dados* (`need_more`, `report`); a regra
//!   decide a partir deles e dos budgets de [`ResearchConfig`].
//! - A verificação de citações (`[n]` → fonte `n`) é parte do reducer: um relatório que cita fonte
//!   inexistente é rejeitado e a síntese é repetida até `max_synthesis_attempts`.
//! - O estado de verificação do doc (`Verifying`) é instantâneo aqui, então não é uma fase.
//!
//! Eventos duplicados ou fora de ordem são **erros** (`ResearchError`) e não entram no log: o
//! executor deve deduplicar entregas por `effect_id` ([`kit_fsm::Pending::id`]).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use kit_fsm::{Machine, Transition};
use serde::{Deserialize, Serialize};
use url::Url;

/// Budgets e política de retry. Fazem parte do evento `Started`, logo ficam gravados no log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchConfig {
    /// Máximo de rodadas busca→leitura→avaliação.
    pub max_iterations: u32,
    /// Máximo de URLs distintas aceitas no total.
    pub max_sources: usize,
    /// Máximo de buscas por rodada (as perguntas extras da LLM são truncadas).
    pub max_queries_per_round: usize,
    /// Retentativas por efeito externo (busca, leitura, LLM, persistência).
    pub max_retries: u32,
    /// Tentativas de síntese até a verificação de citações passar.
    pub max_synthesis_attempts: u32,
}

impl Default for ResearchConfig {
    fn default() -> Self {
        Self {
            max_iterations: 3,
            max_sources: 10,
            max_queries_per_round: 3,
            max_retries: 2,
            max_synthesis_attempts: 2,
        }
    }
}

/// Resultado de busca.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    /// URL do resultado.
    pub url: String,
    /// Título, se houver.
    pub title: Option<String>,
}

/// Fonte já lida. A posição (1-based) na lista é o número da citação `[n]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// URL canônica.
    pub url: String,
    /// Título.
    pub title: Option<String>,
    /// Texto extraído.
    pub text: String,
}

/// Pedido estruturado à LLM. A resposta é sempre JSON (ver [`GapCheck`] e [`Synthesis`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmRequest {
    /// "Falta evidência?" → responder com [`GapCheck`].
    GapCheck {
        /// Pergunta original.
        question: String,
        /// Evidências numeradas pela posição.
        evidence: Vec<Evidence>,
    },
    /// "Escreva o relatório com citações `[n]`" → responder com [`Synthesis`].
    Synthesize {
        /// Pergunta original.
        question: String,
        /// Evidências numeradas pela posição.
        evidence: Vec<Evidence>,
    },
}

/// Resposta esperada de [`LlmRequest::GapCheck`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GapCheck {
    /// Há lacunas que justificam outra rodada?
    pub need_more: bool,
    /// Novas buscas sugeridas (ignoradas se `need_more` for falso).
    #[serde(default)]
    pub questions: Vec<String>,
}

/// Resposta esperada de [`LlmRequest::Synthesize`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Synthesis {
    /// Relatório em Markdown, citando fontes como `[1]`, `[2]`…
    pub report: String,
}

/// Escrita final do resultado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistOp {
    /// Pergunta original.
    pub question: String,
    /// Relatório verificado.
    pub report: String,
    /// Fontes, na ordem das citações.
    pub sources: Vec<Evidence>,
    /// Instante de início da pesquisa (do evento `Started`): o relógio do gravador, determinístico.
    pub started_at: DateTime<Utc>,
}

/// Exportação do resultado (ADR-015): memória portátil (OKF/Skill/Brief).
///
/// Só carrega dados que já estão no log (`Started.at` e `Persisted.at`) — o reducer nunca lê o
/// relógio. O conteúdo é o mesmo relatório verificado gravado por [`PersistOp`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOp {
    /// Pergunta original.
    pub question: String,
    /// Relatório verificado.
    pub report: String,
    /// Fontes, na ordem das citações.
    pub sources: Vec<Evidence>,
    /// Instante de início (do evento `Started`).
    pub started_at: DateTime<Utc>,
    /// Instante em que a gravação foi confirmada (do evento `Persisted`). Usado como
    /// `generated.at` da projeção exportada.
    pub completed_at: DateTime<Utc>,
}

/// Efeito colateral pedido pelo reducer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    /// Buscar na web.
    Search {
        /// Consulta.
        query: String,
    },
    /// Baixar e extrair uma página (deve passar pelo guard SSRF do `kit-web-fetch`).
    Fetch {
        /// URL canônica.
        url: String,
    },
    /// Chamar a LLM (BYOK ou harness).
    CallLlm(LlmRequest),
    /// Gravar o resultado.
    Persist(PersistOp),
    /// Exportar memória portátil do resultado (ADR-015). Falha aqui é **não-fatal**: o relatório
    /// já está gravado pelo `Persist`.
    ExportMemory(ExportOp),
}

/// Fato ocorrido no mundo externo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// Início. O relógio entra aqui (nunca é lido pelo reducer).
    Started {
        /// Instante de início.
        at: DateTime<Utc>,
        /// Pergunta de pesquisa.
        question: String,
        /// Budgets.
        cfg: ResearchConfig,
    },
    /// Resposta de uma busca.
    SearchReturned {
        /// Consulta respondida (igual à do efeito).
        query: String,
        /// Resultados.
        hits: Vec<Hit>,
    },
    /// Página lida.
    Fetched {
        /// URL canônica (igual à do efeito).
        url: String,
        /// Título extraído.
        title: Option<String>,
        /// Texto extraído.
        text: String,
    },
    /// Resposta JSON da LLM ao pedido em andamento.
    LlmReplied {
        /// Saída (validada aqui contra [`GapCheck`]/[`Synthesis`]).
        output: serde_json::Value,
    },
    /// Resultado gravado. `at` é o relógio injetado pelo executor (vira `completed_at`).
    Persisted {
        /// Instante em que a gravação foi confirmada.
        at: DateTime<Utc>,
    },
    /// Memória exportada (ADR-015). Carrega só o resumo do que foi escrito, para auditoria.
    MemoryExported {
        /// Arquivos escritos nesta exportação (0 quando o bundle já estava atualizado).
        files: u32,
        /// `true` se o bundle mudou; `false` se o hash era o mesmo (escrita pulada).
        written: bool,
        /// SHA-256 canônico (JCS) da projeção exportada (hex curto do `kit-memory-export`).
        projection_sha256: String,
    },
    /// Um efeito falhou. A máquina conta as falhas por efeito (não confia no executor).
    EffectFailed {
        /// O efeito que falhou (igual ao emitido).
        effect: Effect,
        /// Descrição do erro (só para o log).
        error: String,
    },
}

impl Event {
    fn name(&self) -> &'static str {
        match self {
            Self::Started { .. } => "Started",
            Self::SearchReturned { .. } => "SearchReturned",
            Self::Fetched { .. } => "Fetched",
            Self::LlmReplied { .. } => "LlmReplied",
            Self::Persisted { .. } => "Persisted",
            Self::MemoryExported { .. } => "MemoryExported",
            Self::EffectFailed { .. } => "EffectFailed",
        }
    }
}

/// Fase da pesquisa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Aguardando `Started`.
    Idle,
    /// Esperando respostas de busca.
    Searching {
        /// Rodada (1-based).
        iter: u32,
        /// Consultas ainda sem resposta.
        awaiting: BTreeSet<String>,
    },
    /// Esperando leituras de página.
    Fetching {
        /// Rodada (1-based).
        iter: u32,
        /// URLs ainda sem resposta.
        awaiting: BTreeSet<String>,
    },
    /// Esperando a LLM responder "falta evidência?".
    Assessing {
        /// Rodada (1-based).
        iter: u32,
    },
    /// Esperando a LLM escrever o relatório.
    Synthesizing,
    /// Esperando a gravação.
    Persisting,
    /// Concluída.
    Done,
    /// Terminou sem resultado.
    Failed {
        /// Motivo.
        reason: String,
    },
}

impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Searching { .. } => "Searching",
            Self::Fetching { .. } => "Fetching",
            Self::Assessing { .. } => "Assessing",
            Self::Synthesizing => "Synthesizing",
            Self::Persisting => "Persisting",
            Self::Done => "Done",
            Self::Failed { .. } => "Failed",
        }
    }
}

/// Estado derivado do log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchState {
    /// Fase atual.
    pub phase: Phase,
    /// Pergunta original.
    pub question: String,
    /// Instante de início (vindo do evento `Started`).
    pub started_at: Option<DateTime<Utc>>,
    /// Budgets em vigor.
    pub cfg: ResearchConfig,
    /// Fontes lidas, em ordem de chegada (posição = número da citação).
    pub evidence: Vec<Evidence>,
    /// Relatório verificado, quando houver.
    pub report: Option<String>,
    /// Instante confirmado pelo evento `Persisted` (pré-requisito da exportação).
    persisted_at: Option<DateTime<Utc>>,
    /// Motivo da falha de exportação, quando a política desistiu (não-fatal: a pesquisa conclui).
    export_error: Option<String>,
    seen: BTreeSet<String>,
    to_fetch: BTreeSet<String>,
    failures: BTreeMap<String, u32>,
    llm_failures: u32,
    synthesis_attempts: u32,
}

impl Effect {
    /// Chave estável do efeito dentro de uma rodada (consulta, URL…).
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Search { query } => format!("search:{query}"),
            Self::Fetch { url } => format!("fetch:{url}"),
            Self::CallLlm(LlmRequest::GapCheck { .. }) => "llm:gap-check".to_owned(),
            Self::CallLlm(LlmRequest::Synthesize { .. }) => "llm:synthesize".to_owned(),
            Self::Persist(_) => "persist".to_owned(),
            Self::ExportMemory(_) => "export-memory".to_owned(),
        }
    }
}

impl ResearchState {
    /// Trabalho **em aberto**, derivado só do estado (e não do último evento).
    ///
    /// É o que um executor deve (re)entregar após uma queda: `Run::pending` só guarda os efeitos
    /// do último evento, o que perde o resto de um fan-out (várias buscas/leituras).
    #[must_use]
    pub fn outstanding(&self) -> Vec<Effect> {
        match &self.phase {
            Phase::Searching { awaiting, .. } => awaiting
                .iter()
                .map(|query| Effect::Search {
                    query: query.clone(),
                })
                .collect(),
            Phase::Fetching { awaiting, .. } => awaiting
                .iter()
                .map(|url| Effect::Fetch { url: url.clone() })
                .collect(),
            Phase::Assessing { .. } => vec![Effect::CallLlm(LlmRequest::GapCheck {
                question: self.question.clone(),
                evidence: self.evidence.clone(),
            })],
            Phase::Synthesizing => vec![Effect::CallLlm(synthesis_request(self))],
            // Duas etapas na mesma fase: gravar (Persist) e, só depois de `Persisted`, exportar.
            // O flag vem do log (`Persisted.at`), então replay/reabertura não re-executa o que já
            // foi concluído.
            Phase::Persisting if self.persisted_at.is_none() => {
                vec![Effect::Persist(persist_op(self))]
            }
            Phase::Persisting => vec![Effect::ExportMemory(export_op(self))],
            Phase::Idle | Phase::Done | Phase::Failed { .. } => Vec::new(),
        }
    }

    /// Rodada atual (1-based; 0 fora das fases de rodada).
    #[must_use]
    pub fn iteration(&self) -> u32 {
        match &self.phase {
            Phase::Searching { iter, .. }
            | Phase::Fetching { iter, .. }
            | Phase::Assessing { iter } => *iter,
            _ => 0,
        }
    }

    /// Instante de conclusão gravado no log (`Persisted.at`), quando a gravação já foi confirmada.
    #[must_use]
    pub fn completed_at(&self) -> Option<DateTime<Utc>> {
        self.persisted_at
    }

    /// Falha de exportação que esgotou os retries (não fatal: o relatório já está gravado).
    #[must_use]
    pub fn export_error(&self) -> Option<&str> {
        self.export_error.as_deref()
    }

    /// Quantas vezes `effect` já falhou/foi rejeitado nesta rodada (0 = primeira tentativa).
    /// Muda a cada retry, então serve de parte da identidade de uma tarefa.
    #[must_use]
    pub fn attempt_of(&self, effect: &Effect) -> u32 {
        match effect {
            Effect::CallLlm(_) => self.llm_failures + self.synthesis_attempts,
            other => self
                .failures
                .get(&failure_key(self, other))
                .copied()
                .unwrap_or(0),
        }
    }
}

impl Default for ResearchState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            question: String::new(),
            started_at: None,
            cfg: ResearchConfig::default(),
            evidence: Vec::new(),
            report: None,
            persisted_at: None,
            export_error: None,
            seen: BTreeSet::new(),
            to_fetch: BTreeSet::new(),
            failures: BTreeMap::new(),
            llm_failures: 0,
            synthesis_attempts: 0,
        }
    }
}

/// Violações de invariante.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ResearchError {
    /// `Started` com dados inválidos.
    #[error("entrada inválida: {0}")]
    InvalidInput(&'static str),
    /// Evento que não cabe na fase atual (fora de ordem, duplicado ou após o fim).
    #[error("evento {event} inesperado na fase {phase}")]
    Unexpected {
        /// Evento recebido.
        event: &'static str,
        /// Fase em que chegou.
        phase: &'static str,
    },
    /// Resposta para algo que não estava pendente.
    #[error("resposta para {0:?}, que não está pendente")]
    NotAwaited(String),
}

/// A máquina de pesquisa. Use com [`kit_fsm::Run`].
#[derive(Debug, Clone, Copy)]
pub struct ResearchMachine;

type Step = Result<Transition<ResearchMachine>, ResearchError>;

impl Machine for ResearchMachine {
    type State = ResearchState;
    type Event = Event;
    type Effect = Effect;
    type Error = ResearchError;

    fn initial() -> ResearchState {
        ResearchState::default()
    }

    fn reduce(state: &ResearchState, event: &Event) -> Step {
        match (&state.phase, event) {
            (Phase::Idle, Event::Started { at, question, cfg }) => {
                started(state, *at, question, cfg)
            }
            (Phase::Searching { iter, awaiting }, Event::SearchReturned { query, hits }) => {
                let awaiting = take(awaiting, query)?;
                let mut next = state.clone();
                for hit in hits {
                    if next.seen.len() >= next.cfg.max_sources {
                        break;
                    }
                    if let Some(url) = canonical(&hit.url)
                        && next.seen.insert(url.clone())
                    {
                        next.to_fetch.insert(url);
                    }
                }
                Ok(search_progress(next, *iter, awaiting))
            }
            (
                Phase::Searching { iter, awaiting },
                Event::EffectFailed {
                    effect: effect @ Effect::Search { query },
                    ..
                },
            ) => {
                let mut awaiting = take_checked(awaiting, query)?;
                let (next, failures) = bump(state, effect);
                if failures <= next.cfg.max_retries {
                    return Ok((next, vec![effect.clone()]));
                }
                awaiting.remove(query); // degrada: segue sem esta busca
                Ok(search_progress(next, *iter, awaiting))
            }
            (Phase::Fetching { iter, awaiting }, Event::Fetched { url, title, text }) => {
                let awaiting = take(awaiting, url)?;
                let mut next = state.clone();
                next.evidence.push(Evidence {
                    url: url.clone(),
                    title: title.clone(),
                    text: text.clone(),
                });
                Ok(fetch_progress(next, *iter, awaiting))
            }
            (
                Phase::Fetching { iter, awaiting },
                Event::EffectFailed {
                    effect: effect @ Effect::Fetch { url },
                    ..
                },
            ) => {
                let mut awaiting = take_checked(awaiting, url)?;
                let (next, failures) = bump(state, effect);
                if failures <= next.cfg.max_retries {
                    return Ok((next, vec![effect.clone()]));
                }
                awaiting.remove(url);
                Ok(fetch_progress(next, *iter, awaiting))
            }
            (Phase::Assessing { iter }, Event::LlmReplied { output }) => {
                match serde_json::from_value::<GapCheck>(output.clone()) {
                    Ok(gap) => Ok(after_gap_check(state, *iter, &gap)),
                    Err(_) => Ok(llm_failed(state)),
                }
            }
            (Phase::Synthesizing, Event::LlmReplied { output }) => {
                match serde_json::from_value::<Synthesis>(output.clone()) {
                    Ok(done) => Ok(after_synthesis(state, done.report)),
                    Err(_) => Ok(llm_failed(state)),
                }
            }
            (
                Phase::Assessing { .. } | Phase::Synthesizing,
                Event::EffectFailed {
                    effect: Effect::CallLlm(_),
                    ..
                },
            ) => Ok(llm_failed(state)),
            (Phase::Persisting, Event::Persisted { at }) if state.persisted_at.is_none() => {
                let mut next = state.clone();
                next.persisted_at = Some(*at);
                // A fase continua `Persisting` até a exportação concluir (ou desistir).
                let effect = Effect::ExportMemory(export_op(&next));
                Ok((next, vec![effect]))
            }
            (Phase::Persisting, Event::MemoryExported { .. }) if state.persisted_at.is_some() => {
                let mut next = state.clone();
                next.phase = Phase::Done;
                Ok((next, vec![]))
            }
            (
                Phase::Persisting,
                Event::EffectFailed {
                    effect: effect @ Effect::ExportMemory(_),
                    error,
                },
            ) if state.persisted_at.is_some() => {
                let (next, failures) = bump(state, effect);
                if failures <= next.cfg.max_retries {
                    return Ok((next, vec![effect.clone()]));
                }
                // Não-fatal por decisão: o relatório já está no cofre. Conclui registrando o motivo
                // (`ResearchState::export_error`) em vez de transformar a pesquisa em `Failed`.
                let mut next = next;
                next.export_error = Some(error.clone());
                next.phase = Phase::Done;
                Ok((next, vec![]))
            }
            (
                Phase::Persisting,
                Event::EffectFailed {
                    effect: effect @ Effect::Persist(_),
                    ..
                },
            ) => {
                let (next, failures) = bump(state, effect);
                if failures <= next.cfg.max_retries {
                    Ok((next, vec![effect.clone()]))
                } else {
                    Ok(fail(next, "falha ao gravar o resultado"))
                }
            }
            (phase, event) => Err(ResearchError::Unexpected {
                event: event.name(),
                phase: phase.name(),
            }),
        }
    }
}

fn started(state: &ResearchState, at: DateTime<Utc>, question: &str, cfg: &ResearchConfig) -> Step {
    let question = question.trim();
    if question.is_empty() {
        return Err(ResearchError::InvalidInput("pergunta vazia"));
    }
    if cfg.max_iterations == 0 || cfg.max_sources == 0 || cfg.max_queries_per_round == 0 {
        return Err(ResearchError::InvalidInput("budgets devem ser ≥ 1"));
    }
    let mut next = state.clone();
    next.question = question.to_owned();
    next.started_at = Some(at);
    next.cfg = cfg.clone();
    let query = question.to_owned();
    next.phase = Phase::Searching {
        iter: 1,
        awaiting: BTreeSet::from([query.clone()]),
    };
    Ok((next, vec![Effect::Search { query }]))
}

/// Remove `key` de `awaiting` ou falha se não estava pendente.
fn take(awaiting: &BTreeSet<String>, key: &str) -> Result<BTreeSet<String>, ResearchError> {
    let mut rest = take_checked(awaiting, key)?;
    rest.remove(key);
    Ok(rest)
}

fn take_checked(awaiting: &BTreeSet<String>, key: &str) -> Result<BTreeSet<String>, ResearchError> {
    if awaiting.contains(key) {
        Ok(awaiting.clone())
    } else {
        Err(ResearchError::NotAwaited(key.to_owned()))
    }
}

/// Apenas http(s), sem fragmento. Devolve `None` para o que não é URL utilizável.
fn canonical(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

fn search_progress(
    mut next: ResearchState,
    iter: u32,
    awaiting: BTreeSet<String>,
) -> Transition<ResearchMachine> {
    if !awaiting.is_empty() {
        next.phase = Phase::Searching { iter, awaiting };
        return (next, vec![]);
    }
    let urls = std::mem::take(&mut next.to_fetch);
    if urls.is_empty() {
        return assess_or_fail(next, iter);
    }
    let effects = urls
        .iter()
        .map(|url| Effect::Fetch { url: url.clone() })
        .collect();
    next.phase = Phase::Fetching {
        iter,
        awaiting: urls,
    };
    (next, effects)
}

fn fetch_progress(
    mut next: ResearchState,
    iter: u32,
    awaiting: BTreeSet<String>,
) -> Transition<ResearchMachine> {
    if awaiting.is_empty() {
        assess_or_fail(next, iter)
    } else {
        next.phase = Phase::Fetching { iter, awaiting };
        (next, vec![])
    }
}

fn assess_or_fail(mut next: ResearchState, iter: u32) -> Transition<ResearchMachine> {
    if next.evidence.is_empty() {
        return fail(next, "nenhuma evidência coletada");
    }
    next.llm_failures = 0;
    next.phase = Phase::Assessing { iter };
    let request = LlmRequest::GapCheck {
        question: next.question.clone(),
        evidence: next.evidence.clone(),
    };
    (next, vec![Effect::CallLlm(request)])
}

fn after_gap_check(
    state: &ResearchState,
    iter: u32,
    gap: &GapCheck,
) -> Transition<ResearchMachine> {
    let mut next = state.clone();
    next.llm_failures = 0;
    let questions: BTreeSet<String> = gap
        .questions
        .iter()
        .map(|q| q.trim())
        .filter(|q| !q.is_empty())
        .take(next.cfg.max_queries_per_round)
        .map(str::to_owned)
        .collect();
    let budget_left = iter < next.cfg.max_iterations && next.seen.len() < next.cfg.max_sources;
    if gap.need_more && budget_left && !questions.is_empty() {
        let effects = questions
            .iter()
            .map(|q| Effect::Search { query: q.clone() })
            .collect();
        next.phase = Phase::Searching {
            iter: iter + 1,
            awaiting: questions,
        };
        return (next, effects);
    }
    next.phase = Phase::Synthesizing;
    let request = synthesis_request(&next);
    (next, vec![Effect::CallLlm(request)])
}

fn synthesis_request(state: &ResearchState) -> LlmRequest {
    LlmRequest::Synthesize {
        question: state.question.clone(),
        evidence: state.evidence.clone(),
    }
}

fn after_synthesis(state: &ResearchState, report: String) -> Transition<ResearchMachine> {
    let mut next = state.clone();
    next.llm_failures = 0;
    let bad = invalid_citations(&report, next.evidence.len());
    if report.trim().is_empty() || !bad.is_empty() {
        next.synthesis_attempts += 1;
        if next.synthesis_attempts < next.cfg.max_synthesis_attempts {
            let request = synthesis_request(&next);
            return (next, vec![Effect::CallLlm(request)]);
        }
        return fail(next, "relatório sem citações válidas");
    }
    next.report = Some(report);
    next.phase = Phase::Persisting;
    let op = persist_op(&next);
    (next, vec![Effect::Persist(op)])
}

fn persist_op(state: &ResearchState) -> PersistOp {
    PersistOp {
        question: state.question.clone(),
        report: state.report.clone().unwrap_or_default(),
        sources: state.evidence.clone(),
        started_at: state.started_at.unwrap_or(DateTime::UNIX_EPOCH),
    }
}

fn export_op(state: &ResearchState) -> ExportOp {
    ExportOp {
        question: state.question.clone(),
        report: state.report.clone().unwrap_or_default(),
        sources: state.evidence.clone(),
        started_at: state.started_at.unwrap_or(DateTime::UNIX_EPOCH),
        completed_at: state.persisted_at.unwrap_or(DateTime::UNIX_EPOCH),
    }
}

/// Chave de contagem de falhas: o efeito **dentro da rodada** (a mesma consulta pode voltar).
fn failure_key(state: &ResearchState, effect: &Effect) -> String {
    format!("{}#{}", state.iteration(), effect.key())
}

/// Registra uma falha de `effect` e devolve o novo estado com a contagem (1 = primeira falha).
fn bump(state: &ResearchState, effect: &Effect) -> (ResearchState, u32) {
    let mut next = state.clone();
    let count = next.failures.entry(failure_key(state, effect)).or_insert(0);
    *count += 1;
    let count = *count;
    (next, count)
}

/// Números `[n]` do texto que não apontam para nenhuma das `sources` fontes (1..=sources).
fn invalid_citations(report: &str, sources: usize) -> Vec<usize> {
    let mut bad = Vec::new();
    let mut rest = report;
    while let Some(open) = rest.find('[') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(']') else { break };
        let inner = &rest[..close];
        if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
            match inner.parse::<usize>() {
                Ok(n) if (1..=sources).contains(&n) => {}
                Ok(n) => bad.push(n),
                Err(_) => bad.push(usize::MAX),
            }
        }
    }
    bad
}

/// Falha da LLM (erro do efeito ou saída fora do schema): repete o pedido até `max_retries`.
fn llm_failed(state: &ResearchState) -> Transition<ResearchMachine> {
    let mut next = state.clone();
    next.llm_failures += 1;
    if next.llm_failures > next.cfg.max_retries {
        return fail(next, "a LLM não devolveu uma resposta válida");
    }
    let request = match &next.phase {
        Phase::Assessing { .. } => LlmRequest::GapCheck {
            question: next.question.clone(),
            evidence: next.evidence.clone(),
        },
        _ => synthesis_request(&next),
    };
    (next, vec![Effect::CallLlm(request)])
}

fn fail(mut next: ResearchState, reason: &str) -> Transition<ResearchMachine> {
    next.phase = Phase::Failed {
        reason: reason.to_owned(),
    };
    (next, vec![])
}

#[cfg(test)]
mod tests {
    use super::*;
    use kit_fsm::{EventStore, FsmError, MemoryStore, Run, effect_id};
    use serde_json::json;

    type R = Run<ResearchMachine, MemoryStore>;

    fn at() -> DateTime<Utc> {
        "2026-12-09T12:00:00Z".parse().unwrap()
    }

    /// Relógio da conclusão (vem pelo evento `Persisted`, nunca do reducer).
    fn later() -> DateTime<Utc> {
        "2026-12-09T12:01:00Z".parse().unwrap()
    }

    fn start(cfg: ResearchConfig) -> R {
        let mut run = R::open("run-1", MemoryStore::default()).unwrap();
        run.apply(&Event::Started {
            at: at(),
            question: "  Como funciona X?  ".into(),
            cfg,
        })
        .unwrap();
        run
    }

    fn hit(url: &str) -> Hit {
        Hit {
            url: url.into(),
            title: None,
        }
    }

    fn fx(run: &R) -> Vec<Effect> {
        run.pending().iter().map(|p| p.effect.clone()).collect()
    }

    fn search_ok(run: &mut R, query: &str, urls: &[&str]) {
        run.apply(&Event::SearchReturned {
            query: query.into(),
            hits: urls.iter().map(|u| hit(u)).collect(),
        })
        .unwrap();
    }

    fn fetched(run: &mut R, url: &str) {
        run.apply(&Event::Fetched {
            url: url.into(),
            title: Some("T".into()),
            text: format!("texto de {url}"),
        })
        .unwrap();
    }

    fn reply(run: &mut R, output: serde_json::Value) {
        run.apply(&Event::LlmReplied { output }).unwrap();
    }

    #[test]
    fn happy_path_runs_to_done_with_sorted_deduplicated_fetches() {
        let mut run = start(ResearchConfig::default());
        assert_eq!(
            fx(&run),
            vec![Effect::Search {
                query: "Como funciona X?".into()
            }]
        );
        assert_eq!(run.state().started_at, Some(at()));

        search_ok(
            &mut run,
            "Como funciona X?",
            &[
                "https://b.example/x",
                "https://a.example/y#frag",
                "https://A.example/y",
                "ftp://c/z",
                "lixo",
            ],
        );
        // dedup (fragmento/host em caixa alta), esquemas inválidos ignorados, ordem estável.
        assert_eq!(
            fx(&run),
            vec![
                Effect::Fetch {
                    url: "https://a.example/y".into()
                },
                Effect::Fetch {
                    url: "https://b.example/x".into()
                },
            ]
        );

        fetched(&mut run, "https://b.example/x");
        assert!(run.pending().is_empty(), "ainda falta uma leitura");
        fetched(&mut run, "https://a.example/y");
        assert!(matches!(run.state().phase, Phase::Assessing { iter: 1 }));
        assert!(matches!(
            fx(&run)[..],
            [Effect::CallLlm(LlmRequest::GapCheck { .. })]
        ));

        reply(&mut run, json!({"need_more": false}));
        assert_eq!(run.state().phase, Phase::Synthesizing);

        reply(
            &mut run,
            json!({"report": "X funciona assim [1] e assim [2]."}),
        );
        assert_eq!(run.state().phase, Phase::Persisting);
        let [Effect::Persist(op)] = &fx(&run)[..] else {
            panic!("esperava Persist")
        };
        assert_eq!(op.sources.len(), 2);

        run.apply(&Event::Persisted { at: later() }).unwrap();
        // A fase continua `Persisting` até a exportação concluir (ADR-015).
        assert_eq!(run.state().phase, Phase::Persisting);
        let [Effect::ExportMemory(export)] = &fx(&run)[..] else {
            panic!("esperava ExportMemory")
        };
        assert_eq!(export.completed_at, later());
        assert_eq!(export.started_at, at());
        assert_eq!(export.sources.len(), 2);

        run.apply(&Event::MemoryExported {
            files: 3,
            written: true,
            projection_sha256: "abc123".into(),
        })
        .unwrap();
        assert_eq!(run.state().phase, Phase::Done);
        assert_eq!(
            run.state().report.as_deref(),
            Some("X funciona assim [1] e assim [2].")
        );
        assert!(run.state().export_error().is_none());
    }

    #[test]
    fn gap_check_loops_until_iteration_budget_then_synthesizes() {
        let cfg = ResearchConfig {
            max_iterations: 2,
            ..ResearchConfig::default()
        };
        let mut run = start(cfg);
        search_ok(&mut run, "Como funciona X?", &["https://a.example/1"]);
        fetched(&mut run, "https://a.example/1");

        reply(
            &mut run,
            json!({"need_more": true, "questions": [" q2 ", "q3", "", "q2"]}),
        );
        assert!(matches!(
            run.state().phase,
            Phase::Searching { iter: 2, .. }
        ));
        assert_eq!(
            fx(&run),
            vec![
                Effect::Search { query: "q2".into() },
                Effect::Search { query: "q3".into() }
            ]
        );

        search_ok(&mut run, "q2", &["https://a.example/2"]);
        search_ok(&mut run, "q3", &[]);
        fetched(&mut run, "https://a.example/2");
        // iter == max_iterations: mesmo com need_more=true, a regra manda sintetizar.
        reply(&mut run, json!({"need_more": true, "questions": ["q4"]}));
        assert_eq!(run.state().phase, Phase::Synthesizing);
    }

    #[test]
    fn max_sources_caps_accepted_urls() {
        let cfg = ResearchConfig {
            max_sources: 2,
            ..ResearchConfig::default()
        };
        let mut run = start(cfg);
        search_ok(
            &mut run,
            "Como funciona X?",
            &["https://a/1", "https://a/2", "https://a/3"],
        );
        assert_eq!(fx(&run).len(), 2);
    }

    #[test]
    fn failed_effects_retry_then_degrade() {
        let mut run = start(ResearchConfig {
            max_retries: 1,
            ..ResearchConfig::default()
        });
        let search = Effect::Search {
            query: "Como funciona X?".into(),
        };
        // tentativa 1 ≤ max_retries → reemite o mesmo efeito, com o mesmo conteúdo.
        run.apply(&Event::EffectFailed {
            effect: search.clone(),
            error: "timeout".into(),
        })
        .unwrap();
        assert_eq!(fx(&run), vec![search.clone()]);
        // tentativa 2 > max_retries → a busca é descartada; sem evidência nenhuma → Failed.
        run.apply(&Event::EffectFailed {
            effect: search,
            error: "timeout".into(),
        })
        .unwrap();
        assert!(
            matches!(&run.state().phase, Phase::Failed { reason } if reason.contains("evidência"))
        );
    }

    #[test]
    fn one_failed_fetch_does_not_sink_the_run() {
        let mut run = start(ResearchConfig {
            max_retries: 0,
            ..ResearchConfig::default()
        });
        search_ok(
            &mut run,
            "Como funciona X?",
            &["https://a/1", "https://b/2"],
        );
        run.apply(&Event::EffectFailed {
            effect: Effect::Fetch {
                url: "https://a/1".into(),
            },
            error: "SSRF".into(),
        })
        .unwrap();
        fetched(&mut run, "https://b/2");
        assert!(matches!(run.state().phase, Phase::Assessing { .. }));
        assert_eq!(run.state().evidence.len(), 1);
    }

    #[test]
    fn invalid_llm_output_is_retried_then_fails() {
        let mut run = start(ResearchConfig {
            max_retries: 1,
            ..ResearchConfig::default()
        });
        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        fetched(&mut run, "https://a/1");
        reply(&mut run, json!({"talvez": 1})); // fora do schema
        assert!(matches!(run.state().phase, Phase::Assessing { .. }));
        assert!(matches!(
            fx(&run)[..],
            [Effect::CallLlm(LlmRequest::GapCheck { .. })]
        ));
        reply(&mut run, json!("texto solto"));
        assert!(matches!(run.state().phase, Phase::Failed { .. }));
    }

    #[test]
    fn dangling_citation_is_rejected_and_synthesis_retried() {
        let mut run = start(ResearchConfig::default()); // 2 tentativas de síntese
        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        fetched(&mut run, "https://a/1");
        reply(&mut run, json!({"need_more": false}));

        reply(&mut run, json!({"report": "cita fonte fantasma [2]"}));
        assert_eq!(
            run.state().phase,
            Phase::Synthesizing,
            "1ª tentativa rejeitada"
        );
        assert!(matches!(
            fx(&run)[..],
            [Effect::CallLlm(LlmRequest::Synthesize { .. })]
        ));

        reply(&mut run, json!({"report": "ainda errado [0]"}));
        assert!(matches!(run.state().phase, Phase::Failed { .. }));
    }

    #[test]
    fn markdown_links_and_non_numeric_brackets_are_not_citations() {
        assert!(invalid_citations("veja [docs](https://x) e [nota] e [1]", 1).is_empty());
        assert_eq!(
            invalid_citations("[3] [1] [99999999999999999999999]", 2),
            vec![3, usize::MAX]
        );
        assert!(invalid_citations("sem citações", 0).is_empty());
    }

    #[test]
    fn out_of_order_and_duplicate_events_are_rejected_and_not_logged() {
        let mut run = start(ResearchConfig::default());
        let err = run.apply(&Event::Persisted { at: later() }).unwrap_err();
        assert!(matches!(
            err,
            FsmError::Reducer {
                seq: 2,
                source: ResearchError::Unexpected {
                    event: "Persisted",
                    phase: "Searching"
                }
            }
        ));
        let err = run
            .apply(&Event::SearchReturned {
                query: "outra".into(),
                hits: vec![],
            })
            .unwrap_err();
        assert!(matches!(
            err,
            FsmError::Reducer {
                source: ResearchError::NotAwaited(_),
                ..
            }
        ));

        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        let dup = run.apply(&Event::SearchReturned {
            query: "Como funciona X?".into(),
            hits: vec![],
        });
        assert!(dup.is_err(), "resposta duplicada");
        assert_eq!(
            run.last_seq(),
            2,
            "só Started e a 1ª SearchReturned foram gravados"
        );
    }

    #[test]
    fn started_validates_input() {
        let mut run = R::open("r", MemoryStore::default()).unwrap();
        let blank = Event::Started {
            at: at(),
            question: "   ".into(),
            cfg: ResearchConfig::default(),
        };
        assert!(run.apply(&blank).is_err());
        let zero = Event::Started {
            at: at(),
            question: "q".into(),
            cfg: ResearchConfig {
                max_sources: 0,
                ..ResearchConfig::default()
            },
        };
        assert!(run.apply(&zero).is_err());
    }

    #[test]
    fn terminal_phases_reject_everything() {
        let mut run = start(ResearchConfig {
            max_retries: 0,
            ..ResearchConfig::default()
        });
        run.apply(&Event::EffectFailed {
            effect: Effect::Search {
                query: "Como funciona X?".into(),
            },
            error: "x".into(),
        })
        .unwrap();
        assert!(matches!(run.state().phase, Phase::Failed { .. }));
        assert!(run.apply(&Event::Persisted { at: later() }).is_err());
    }

    #[test]
    fn crash_recovery_replays_log_and_reemits_same_effect_ids() {
        let mut run = start(ResearchConfig::default());
        search_ok(
            &mut run,
            "Como funciona X?",
            &["https://a/1", "https://b/2"],
        );
        let before = run.pending().to_vec();
        assert_eq!(before[0].id, effect_id("run-1", 2, 0));

        let store = run.into_store();
        assert_eq!(store.load("run-1").unwrap().len(), 2);
        let reopened = R::open("run-1", store).unwrap(); // "reinício do processo"
        assert_eq!(reopened.pending(), before.as_slice());
        assert!(matches!(
            reopened.state().phase,
            Phase::Fetching { iter: 1, .. }
        ));
    }

    #[test]
    fn outstanding_keeps_unanswered_fanout_work_after_partial_progress() {
        let mut run = start(ResearchConfig::default());
        search_ok(
            &mut run,
            "Como funciona X?",
            &["https://a/1", "https://b/2"],
        );
        fetched(&mut run, "https://a/1");
        // `pending` só tem os efeitos do último evento (nenhum), mas ainda falta a leitura de b/2.
        assert!(run.pending().is_empty());
        assert_eq!(
            run.state().outstanding(),
            vec![Effect::Fetch {
                url: "https://b/2".into()
            }]
        );
        // e sobrevive a um "reinício".
        let reopened = R::open("run-1", run.into_store()).unwrap();
        assert_eq!(reopened.state().outstanding().len(), 1);
    }

    #[test]
    fn attempt_counter_changes_after_each_failure_and_is_per_round() {
        let mut run = start(ResearchConfig {
            max_retries: 2,
            ..ResearchConfig::default()
        });
        let search = Effect::Search {
            query: "Como funciona X?".into(),
        };
        assert_eq!(run.state().attempt_of(&search), 0);
        for expected in [1, 2] {
            run.apply(&Event::EffectFailed {
                effect: search.clone(),
                error: "x".into(),
            })
            .unwrap();
            assert_eq!(run.state().attempt_of(&search), expected);
        }
    }

    #[test]
    fn persist_op_carries_the_logged_start_time() {
        let mut run = start(ResearchConfig::default());
        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        fetched(&mut run, "https://a/1");
        reply(&mut run, json!({"need_more": false}));
        reply(&mut run, json!({"report": "ok [1]"}));
        let [Effect::Persist(op)] = &run.state().outstanding()[..] else {
            panic!("esperava Persist");
        };
        assert_eq!(op.started_at, at());
        assert_eq!(op.sources.len(), 1);
    }

    #[test]
    fn identical_logs_produce_identical_states() {
        let drive = || {
            let mut run = start(ResearchConfig::default());
            search_ok(
                &mut run,
                "Como funciona X?",
                &["https://b/2", "https://a/1"],
            );
            fetched(&mut run, "https://a/1");
            fetched(&mut run, "https://b/2");
            reply(&mut run, json!({"need_more": false}));
            reply(&mut run, json!({"report": "ok [1][2]"}));
            run.state().clone()
        };
        assert_eq!(drive(), drive());
    }

    // ── exportação de memória (ADR-015) ──────────────────────────────────────────────────

    /// Leva a pesquisa até `Persisting` já gravada, devolvendo o run.
    fn persisted_run(cfg: ResearchConfig) -> R {
        let mut run = start(cfg);
        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        fetched(&mut run, "https://a/1");
        reply(&mut run, json!({"need_more": false}));
        reply(&mut run, json!({"report": "ok [1]"}));
        run.apply(&Event::Persisted { at: later() }).unwrap();
        run
    }

    fn export_of(run: &R) -> ExportOp {
        match &fx(run)[..] {
            [Effect::ExportMemory(op)] => op.clone(),
            other => panic!("esperava só ExportMemory, veio {other:?}"),
        }
    }

    fn exported(run: &mut R) {
        run.apply(&Event::MemoryExported {
            files: 2,
            written: true,
            projection_sha256: "h".into(),
        })
        .unwrap();
    }

    #[test]
    fn persisted_emits_export_effect_before_done() {
        let mut run = persisted_run(ResearchConfig::default());
        assert_eq!(run.state().phase, Phase::Persisting);
        assert_eq!(run.state().completed_at(), Some(later()));

        let op = export_of(&run);
        assert_eq!(op.report, "ok [1]");
        assert_eq!(op.question, "Como funciona X?");
        assert_eq!(op.started_at, at());
        assert_eq!(op.completed_at, later());
        assert_eq!(op.sources.len(), 1);

        exported(&mut run);
        assert_eq!(run.state().phase, Phase::Done);
        assert!(fx(&run).is_empty());
    }

    #[test]
    fn export_effect_carries_no_clock_and_is_deterministic() {
        let build = || {
            let run = persisted_run(ResearchConfig::default());
            (fx(&run), run.state().clone())
        };
        let (first, state_a) = build();
        let (second, state_b) = build();
        assert_eq!(first, second);
        assert_eq!(state_a, state_b);
    }

    #[test]
    fn replay_after_memory_exported_is_done_without_pending_effects() {
        let mut run = persisted_run(ResearchConfig::default());
        exported(&mut run);

        let reopened = R::open("run-1", run.into_store()).unwrap();
        assert_eq!(reopened.state().phase, Phase::Done);
        assert!(reopened.pending().is_empty());
        assert!(reopened.state().outstanding().is_empty());
    }

    #[test]
    fn replay_reconstructs_the_pending_export_without_repeating_persist() {
        let run = persisted_run(ResearchConfig::default());
        let reopened = R::open("run-1", run.into_store()).unwrap();

        assert_eq!(reopened.state().phase, Phase::Persisting);
        let outstanding = reopened.state().outstanding();
        assert_eq!(outstanding.len(), 1, "só a exportação continua pendente");
        assert!(matches!(outstanding[0], Effect::ExportMemory(_)));
        assert!(
            !outstanding.iter().any(|e| matches!(e, Effect::Persist(_))),
            "a gravação já concluída não pode ser reemitida"
        );
        // `Run::pending` reflete o efeito do último evento (`Persisted`).
        assert!(matches!(
            reopened.pending()[..],
            [kit_fsm::Pending {
                effect: Effect::ExportMemory(_),
                ..
            }]
        ));
    }

    #[test]
    fn replay_before_persist_still_emits_only_persist() {
        let mut run = start(ResearchConfig::default());
        search_ok(&mut run, "Como funciona X?", &["https://a/1"]);
        fetched(&mut run, "https://a/1");
        reply(&mut run, json!({"need_more": false}));
        reply(&mut run, json!({"report": "ok [1]"}));

        let reopened = R::open("run-1", run.into_store()).unwrap();
        assert!(matches!(
            reopened.state().outstanding()[..],
            [Effect::Persist(_)]
        ));
    }

    #[test]
    fn memory_exported_before_persisted_is_rejected() {
        let mut run = start(ResearchConfig::default());
        let err = run
            .apply(&Event::MemoryExported {
                files: 0,
                written: false,
                projection_sha256: String::new(),
            })
            .unwrap_err();
        assert!(matches!(
            err,
            FsmError::Reducer {
                source: ResearchError::Unexpected {
                    event: "MemoryExported",
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn duplicate_persisted_is_rejected() {
        let mut run = persisted_run(ResearchConfig::default());
        let err = run.apply(&Event::Persisted { at: later() }).unwrap_err();
        assert!(matches!(
            err,
            FsmError::Reducer {
                source: ResearchError::Unexpected {
                    event: "Persisted",
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn duplicate_memory_exported_after_done_is_rejected() {
        let mut run = persisted_run(ResearchConfig::default());
        exported(&mut run);
        assert!(
            run.apply(&Event::MemoryExported {
                files: 0,
                written: false,
                projection_sha256: String::new(),
            })
            .is_err()
        );
    }

    #[test]
    fn export_failure_is_retried_with_the_same_effect_then_gives_up_non_fatally() {
        let mut run = persisted_run(ResearchConfig {
            max_retries: 1,
            ..ResearchConfig::default()
        });
        let effect = Effect::ExportMemory(export_of(&run));

        run.apply(&Event::EffectFailed {
            effect: effect.clone(),
            error: "disco cheio".into(),
        })
        .unwrap();
        assert_eq!(fx(&run), vec![effect.clone()], "1ª falha reemite o efeito");
        assert_eq!(run.state().phase, Phase::Persisting);
        assert_eq!(run.state().attempt_of(&effect), 1);

        run.apply(&Event::EffectFailed {
            effect,
            error: "disco cheio".into(),
        })
        .unwrap();
        assert_eq!(
            run.state().phase,
            Phase::Done,
            "desiste sem falhar a pesquisa"
        );
        assert_eq!(run.state().export_error(), Some("disco cheio"));
        assert_eq!(
            run.state().report.as_deref(),
            Some("ok [1]"),
            "o relatório continua disponível"
        );
        assert!(fx(&run).is_empty());
    }

    #[test]
    fn export_effect_key_and_outstanding_are_stable() {
        let run = persisted_run(ResearchConfig::default());
        let op = export_of(&run);
        assert_eq!(Effect::ExportMemory(op.clone()).key(), "export-memory");
        assert_eq!(run.state().outstanding(), vec![Effect::ExportMemory(op)]);
        assert_eq!(
            run.state()
                .attempt_of(&Effect::ExportMemory(export_of(&run))),
            0
        );
    }
}
