//! Modo **BYOK** (*bring your own key*): resolve as tarefas do [`HarnessDriver`] sem harness.
//!
//! ```text
//! ByokRunner ── start/status ──▶ HarnessDriver ──▶ Status::Waiting{tasks}
//!     │  Task::Search ─▶ Searcher (busca do usuário)
//!     │  Task::Llm    ─▶ LlmRouter: RoutePolicy escolhe o candidato ─▶ LlmProvider (kit-llm)
//!     │                  checagens programáticas no relatório ─▶ Submission
//!     └── submit ──────────────────────────────────────────────────────┘
//! Done ─▶ avaliação: checagens programáticas + RubricJudge (opcional, só relatório)
//! ```
//!
//! Regras (ADR-009/ADR-014):
//!
//! - A **máquina continua decidindo** as transições: o roteador só escolhe *qual modelo* responde,
//!   e o judge só **avalia** o relatório final (nunca submete nada ao driver).
//! - [`ProviderError::Blocked`] (guarda SSRF do `kit-llm`) é **não-retryável e não-fallback**: a
//!   chamada para no primeiro bloqueio, sem cooldown, sem trocar de candidato e sem virar
//!   `EffectFailed` (a máquina não gasta retries num destino que vai ser recusado de novo). O
//!   run fica parado no passo atual e pode ser retomado com [`ByokRunner::resume`] depois de
//!   corrigir a configuração.
//! - Retry/fallback/cooldown vêm do [`RoutePolicy`] (puro, `backon`). O relógio e a espera vêm de
//!   um [`Clock`] injetado: os testes rodam sem dormir e sem rede.
//! - Saída da LLM que não é JSON, ou relatório que falha nas checagens programáticas, vira
//!   `Submission::Error`: a máquina conta a falha e pede de novo (com novo `task_id`).

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chieko_research::{Evidence, Hit, LlmRequest as ResearchRequest, Phase, ResearchConfig};
use chrono::{DateTime, Utc};
use kit_fsm::EventStore;
use kit_llm::{
    AnthropicAdapter, Capabilities, GeminiAdapter, LlmEventStream, LlmProvider, LlmRequest,
    LlmResponse, Message, ModelId, OpenAiWireAdapter, OutputFormat, ProviderError, ProviderId,
    Role,
};
use kit_router::{
    AttemptRecord, CooldownState, ErrorClass, EvaluationOutcome, HARD_MAX_ATTEMPTS, JudgeError,
    JudgeThresholds, JudgeVerdict, ModelCandidate, PrivacyClass, ProgrammaticReport, RejectReason,
    RouteContext, RouteDecision, RouteError, RoutePolicy, RouteReason, RouteTrace, Rubric,
    TaskKind, run_programmatic_checks,
};
use kit_web_fetch::Fetcher;
use serde::Serialize;
use serde_json::{Value, json};

use crate::{ExecError, HarnessDriver, Persister, Status, Submission, Task};

// ───────────────────────── classificação de erros ─────────────────────────

/// Converte um erro de provider na classe que o [`RoutePolicy`] entende.
///
/// | `ProviderError` | `ErrorClass` | efeito no roteador |
/// |---|---|---|
/// | `Blocked` | `PolicyDenied` | aborta; sem cooldown; sem fallback |
/// | `RateLimited` | `RateLimited` | cooldown + retry/fallback (respeita `Retry-After`) |
/// | `Server`, `Transport`, `Timeout`, `BadRequest{408}` | idem / `Timeout` | cooldown + retry/fallback |
/// | `Auth` | `Auth` | cooldown, troca de candidato |
/// | `BadRequest`, `Config` | `BadRequest` | aborta (corrigir a requisição/configuração) |
/// | `Protocol` | `Contract` | aborta (padrão do `FallbackPolicy`) |
/// | `Unsupported`, `Provider` | `Unknown` | aborta (padrão do `FallbackPolicy`) |
#[must_use]
pub fn classify(error: &ProviderError) -> ErrorClass {
    match error {
        ProviderError::Blocked(_) => ErrorClass::PolicyDenied,
        ProviderError::RateLimited { .. } => ErrorClass::RateLimited,
        ProviderError::Server { .. } => ErrorClass::Server,
        ProviderError::Transport(_) => ErrorClass::Transport,
        ProviderError::Timeout(_) | ProviderError::BadRequest { status: 408, .. } => {
            ErrorClass::Timeout
        }
        ProviderError::Auth { .. } => ErrorClass::Auth,
        ProviderError::BadRequest { .. } | ProviderError::Config(_) => ErrorClass::BadRequest,
        ProviderError::Protocol(_) => ErrorClass::Contract,
        ProviderError::Unsupported(_) | ProviderError::Provider { .. } => ErrorClass::Unknown,
    }
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

// ───────────────────────── relógio ─────────────────────────

/// Relógio e espera injetáveis (o roteador é puro; quem dorme é o executor).
pub trait Clock: Send + Sync {
    /// Instante atual em ms (mesma base dos cooldowns).
    fn now_ms(&self) -> u64;

    /// Espera `ms` milissegundos.
    fn sleep(&self, ms: u64) -> impl Future<Output = ()> + Send;
}

/// Relógio de parede + `tokio::time::sleep`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(duration_ms)
            .unwrap_or(0)
    }

    fn sleep(&self, ms: u64) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(Duration::from_millis(ms))
    }
}

// ───────────────────────── provider heterogêneo sem `dyn` ─────────────────────────

/// Um dos três adapters do `kit-llm`, para registrar candidatos de provedores diferentes no mesmo
/// [`LlmRouter`] sem `dyn` (convenção do workspace).
#[derive(Debug)]
pub enum ByokProvider {
    /// OpenAI Responses/Chat e compatíveis (OpenRouter, NIM, xAI, custom).
    OpenAi(OpenAiWireAdapter),
    /// Gemini (Interactions / Generate Content).
    Gemini(GeminiAdapter),
    /// Anthropic Messages.
    Anthropic(AnthropicAdapter),
}

impl From<OpenAiWireAdapter> for ByokProvider {
    fn from(adapter: OpenAiWireAdapter) -> Self {
        Self::OpenAi(adapter)
    }
}

impl From<GeminiAdapter> for ByokProvider {
    fn from(adapter: GeminiAdapter) -> Self {
        Self::Gemini(adapter)
    }
}

impl From<AnthropicAdapter> for ByokProvider {
    fn from(adapter: AnthropicAdapter) -> Self {
        Self::Anthropic(adapter)
    }
}

impl LlmProvider for ByokProvider {
    fn id(&self) -> ProviderId {
        match self {
            Self::OpenAi(a) => a.id(),
            Self::Gemini(a) => a.id(),
            Self::Anthropic(a) => a.id(),
        }
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        match self {
            Self::OpenAi(a) => a.capabilities(model),
            Self::Gemini(a) => a.capabilities(model),
            Self::Anthropic(a) => a.capabilities(model),
        }
    }

    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError> {
        match self {
            Self::OpenAi(a) => a.complete(request).await,
            Self::Gemini(a) => a.complete(request).await,
            Self::Anthropic(a) => a.complete(request).await,
        }
    }

    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        match self {
            Self::OpenAi(a) => a.stream(request).await,
            Self::Gemini(a) => a.stream(request).await,
            Self::Anthropic(a) => a.stream(request).await,
        }
    }
}

// ───────────────────────── prompts ─────────────────────────

/// Pedido independente de modelo. O [`LlmRouter`] o transforma em [`LlmRequest`] para o candidato
/// escolhido ([`Prompt::request_for`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    /// Tipo de tarefa (entra no [`RouteContext`]).
    pub task: TaskKind,
    /// Rótulo estável (`gap_check`, `synthesis`, `judge`): nome do schema e metadado local.
    pub label: &'static str,
    /// Instruções de sistema.
    pub system: String,
    /// Conteúdo do usuário.
    pub user: String,
    /// JSON Schema da resposta (com `additionalProperties: false`), se houver.
    pub schema: Option<Value>,
}

/// Chave de metadado local (não enviada ao provider) com o rótulo do prompt.
pub const TASK_METADATA_KEY: &str = "chieko.task";

impl Prompt {
    /// Estimativa conservadora de tokens de entrada (~4 bytes por token, arredondado para cima).
    #[must_use]
    pub fn estimated_input_tokens(&self) -> u32 {
        let bytes = self.system.len().saturating_add(self.user.len());
        u32::try_from(bytes.div_ceil(4)).unwrap_or(u32::MAX)
    }

    /// Requisição para `candidate`. O formato de saída depende das capabilities **declaradas** no
    /// provider (`kit-llm`): JSON Schema estrito se `json_schema_strict`, JSON mode se `json_mode`,
    /// senão texto (a resposta é extraída com [`extract_json`]). `Unknown` nunca liga recurso estrito.
    #[must_use]
    pub fn request_for<P: LlmProvider>(
        &self,
        provider: &P,
        candidate: &ModelCandidate,
        max_output_tokens: u32,
    ) -> LlmRequest {
        let model = ModelId::new(candidate.model.clone());
        let caps = provider.capabilities(&model);
        let output_format = match &self.schema {
            Some(schema) if caps.json_schema_strict.is_supported() => OutputFormat::JsonSchema {
                name: self.label.to_owned(),
                schema: schema.clone(),
                strict: true,
            },
            _ if caps.json_mode.is_supported() => OutputFormat::Json,
            _ => OutputFormat::Text,
        };
        let mut request = LlmRequest::user(model, self.user.clone());
        request
            .messages
            .insert(0, Message::text(Role::System, self.system.clone()));
        request.output_format = output_format;
        request.max_output_tokens = Some(max_output_tokens);
        request
            .metadata
            .insert(TASK_METADATA_KEY.to_owned(), self.label.to_owned());
        request
    }
}

fn evidence_block(evidence: &[Evidence]) -> String {
    let mut out = String::new();
    for (n, source) in evidence.iter().enumerate() {
        let title = source
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&source.url);
        out.push_str(&format!(
            "[{}] {} — {}\n{}\n\n",
            n + 1,
            title,
            source.url,
            source.text
        ));
    }
    out
}

/// Schema da resposta de `GapCheck`.
#[must_use]
pub fn gap_check_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "need_more": {"type": "boolean"},
            "questions": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["need_more", "questions"],
        "additionalProperties": false
    })
}

/// Schema da resposta de `Synthesize`.
#[must_use]
pub fn synthesis_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"report": {"type": "string"}},
        "required": ["report"],
        "additionalProperties": false
    })
}

/// Prompt de um pedido da `ResearchMachine`.
#[must_use]
pub fn research_prompt(request: &ResearchRequest) -> Prompt {
    match request {
        ResearchRequest::GapCheck { question, evidence } => Prompt {
            task: TaskKind::Quick,
            label: "gap_check",
            system: "You assess research coverage. Reply ONLY with a JSON object \
                     {\"need_more\": bool, \"questions\": [string]}. Set need_more to true only \
                     if the sources below clearly miss something the question needs; then list \
                     short web search queries."
                .to_owned(),
            user: format!(
                "Question: {question}\n\nSources:\n{}",
                evidence_block(evidence)
            ),
            schema: Some(gap_check_schema()),
        },
        ResearchRequest::Synthesize { question, evidence } => Prompt {
            task: TaskKind::Deep,
            label: "synthesis",
            system: "You write research reports in Markdown. Reply ONLY with a JSON object \
                     {\"report\": string}. Cite sources as [1], [2] by their number below; never \
                     cite a number that is not listed."
                .to_owned(),
            user: format!(
                "Question: {question}\n\nSources:\n{}",
                evidence_block(evidence)
            ),
            schema: Some(synthesis_schema()),
        },
    }
}

/// Prompt do judge para o relatório final.
#[must_use]
pub fn judge_prompt(
    rubric: &Rubric,
    question: &str,
    report: &str,
    evidence: &[Evidence],
) -> Prompt {
    let rubric_json = serde_json::to_string(rubric).unwrap_or_default();
    Prompt {
        task: TaskKind::Judge,
        label: "judge",
        system: format!(
            "You grade a research report against a rubric. Reply ONLY with a JSON object with \
             exactly these keys: rubric_version (\"{}\"), judge_model (your model name), scores \
             (array of {{criterion_id, score in [0,1], rationale}}), safety (\"pass\" or \
             \"fail\"), evidence (array of source ids such as \"source:1\"). No other keys.",
            rubric.version
        ),
        user: format!(
            "Rubric:\n{rubric_json}\n\nQuestion: {question}\n\nReport:\n{report}\n\nSources:\n{}",
            evidence_block(evidence)
        ),
        schema: None,
    }
}

fn strip_fences(text: &str) -> &str {
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map_or(trimmed, |rest| {
            let rest = rest.trim_end();
            rest.strip_suffix("```").unwrap_or(rest)
        });
    inner.trim()
}

/// Extrai o objeto JSON de uma resposta (aceita cercas Markdown e texto em volta). `None` se não
/// houver objeto JSON válido.
#[must_use]
pub fn extract_json(text: &str) -> Option<Value> {
    let inner = strip_fences(text);
    if let Ok(value @ Value::Object(_)) = serde_json::from_str::<Value>(inner) {
        return Some(value);
    }
    let start = inner.find('{')?;
    let end = inner.rfind('}')?;
    if end <= start {
        return None;
    }
    match serde_json::from_str::<Value>(&inner[start..=end]) {
        Ok(value @ Value::Object(_)) => Some(value),
        _ => None,
    }
}

// ───────────────────────── roteador com providers ─────────────────────────

/// Uma tentativa que falhou (auditoria; mensagens já redigidas pelo `kit-llm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttemptLog {
    /// Candidato.
    pub candidate_id: String,
    /// Classe usada pelo roteador.
    pub class: ErrorClass,
    /// Mensagem do erro (sem segredos).
    pub message: String,
}

/// Resposta bem-sucedida e como se chegou nela.
#[derive(Debug, Clone)]
pub struct RoutedReply {
    /// Resposta do provider.
    pub response: LlmResponse,
    /// Decisão que escolheu o candidato que respondeu.
    pub decision: RouteDecision,
    /// Falhas anteriores nesta chamada.
    pub attempts: Vec<AttemptLog>,
}

/// Erros do modo BYOK.
#[derive(Debug, thiserror::Error)]
pub enum ByokError {
    /// Falha do driver/log.
    #[error(transparent)]
    Exec(#[from] ExecError),
    /// A guarda SSRF recusou o destino do provider. Não-retryável e não-fallback.
    #[error("destino do provider bloqueado (candidato {candidate_id}): {message}")]
    Blocked {
        /// Candidato bloqueado.
        candidate_id: String,
        /// Mensagem redigida.
        message: String,
        /// Tentativas da chamada (a última é o bloqueio).
        attempts: Vec<AttemptLog>,
    },
    /// O roteador encerrou a chamada (sem candidato, tentativas esgotadas ou falha não recuperável).
    #[error("roteamento: {route}")]
    Route {
        /// Erro do roteador (com a trilha).
        route: RouteError,
        /// Tentativas que falharam.
        attempts: Vec<AttemptLog>,
    },
    /// Configuração inválida (candidato duplicado, sem provider…).
    #[error("configuração BYOK inválida: {0}")]
    Config(String),
    /// O laço não terminou dentro do limite de passos.
    #[error("limite de {0} passos atingido sem concluir a pesquisa")]
    StepLimit(usize),
    /// A pesquisa está aguardando, mas sem tarefas (não deveria acontecer).
    #[error("pesquisa aguardando sem tarefas em aberto")]
    Stuck,
}

impl ByokError {
    /// Encerra o run sem passar a falha para a máquina? (`Blocked` e `Route::Aborted`: repetir dá o
    /// mesmo resultado.) Os demais erros de rota viram `Submission::Error` e a máquina decide.
    #[must_use]
    pub fn is_fatal(&self) -> bool {
        match self {
            Self::Route { route, .. } => matches!(route, RouteError::Aborted { .. }),
            Self::Exec(_) | Self::Blocked { .. } | Self::Config(_) => true,
            Self::StepLimit(_) | Self::Stuck => true,
        }
    }
}

/// Espera máxima padrão por um cooldown antes de desistir da chamada (2 min).
pub const DEFAULT_MAX_WAIT_MS: u64 = 120_000;

/// Teto padrão de tokens de saída por chamada.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4_096;

/// [`RoutePolicy`] + candidatos + seus providers + estado de cooldown.
#[derive(Debug)]
pub struct LlmRouter<P, C = SystemClock> {
    policy: RoutePolicy,
    candidates: Vec<ModelCandidate>,
    providers: BTreeMap<String, P>,
    cooldowns: Vec<CooldownState>,
    clock: C,
    privacy: PrivacyClass,
    budget_remaining_micros: Option<u64>,
    max_latency_ms: Option<u64>,
    max_output_tokens: u32,
    max_wait_ms: u64,
}

impl<P: LlmProvider, C: Clock> LlmRouter<P, C> {
    /// Roteador vazio.
    #[must_use]
    pub fn new(policy: RoutePolicy, clock: C) -> Self {
        Self {
            policy,
            candidates: Vec::new(),
            providers: BTreeMap::new(),
            cooldowns: Vec::new(),
            clock,
            privacy: PrivacyClass::Any,
            budget_remaining_micros: None,
            max_latency_ms: None,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            max_wait_ms: DEFAULT_MAX_WAIT_MS,
        }
    }

    /// Registra um candidato e o provider que o atende.
    ///
    /// # Errors
    ///
    /// [`ByokError::Config`] se o id já existe ou está vazio.
    pub fn with_candidate(
        mut self,
        candidate: ModelCandidate,
        provider: P,
    ) -> Result<Self, ByokError> {
        if candidate.id.trim().is_empty() {
            return Err(ByokError::Config("candidato com id vazio".to_owned()));
        }
        if self.providers.contains_key(&candidate.id) {
            return Err(ByokError::Config(format!(
                "candidato duplicado: {}",
                candidate.id
            )));
        }
        self.providers.insert(candidate.id.clone(), provider);
        self.candidates.push(candidate);
        Ok(self)
    }

    /// Restrição de privacidade (padrão: `Any`). `LocalOnly` nunca chama candidato cloud.
    #[must_use]
    pub fn with_privacy(mut self, privacy: PrivacyClass) -> Self {
        self.privacy = privacy;
        self
    }

    /// Orçamento total em micro-unidades; cada sucesso desconta o custo **máximo estimado**.
    #[must_use]
    pub fn with_budget_micros(mut self, budget: u64) -> Self {
        self.budget_remaining_micros = Some(budget);
        self
    }

    /// Teto de latência p95 por chamada.
    #[must_use]
    pub fn with_max_latency_ms(mut self, max: u64) -> Self {
        self.max_latency_ms = Some(max);
        self
    }

    /// Teto de tokens de saída por chamada.
    #[must_use]
    pub fn with_max_output_tokens(mut self, max: u32) -> Self {
        self.max_output_tokens = max.max(1);
        self
    }

    /// Espera máxima por um cooldown quando nenhum candidato está disponível agora.
    #[must_use]
    pub fn with_max_wait_ms(mut self, max: u64) -> Self {
        self.max_wait_ms = max;
        self
    }

    /// Cooldowns vigentes (para persistir entre chamadas, se quiser).
    #[must_use]
    pub fn cooldowns(&self) -> &[CooldownState] {
        &self.cooldowns
    }

    /// Orçamento restante.
    #[must_use]
    pub fn budget_remaining_micros(&self) -> Option<u64> {
        self.budget_remaining_micros
    }

    /// Relógio (testes e instrumentação).
    #[must_use]
    pub fn clock(&self) -> &C {
        &self.clock
    }

    fn context(&self, prompt: &Prompt, history: &[AttemptRecord], now_ms: u64) -> RouteContext {
        RouteContext {
            task: prompt.task,
            privacy: self.privacy,
            estimated_input_tokens: prompt.estimated_input_tokens(),
            max_output_tokens: self.max_output_tokens,
            budget_remaining_micros: self.budget_remaining_micros,
            max_latency_ms: self.max_latency_ms,
            required_capabilities: BTreeSet::new(),
            candidates: self.candidates.clone(),
            cooldowns: self.cooldowns.clone(),
            history: history.to_vec(),
            now_ms,
        }
    }

    /// Quanto esperar até um candidato hoje em cooldown voltar (se for dentro de `max_wait_ms`).
    fn cooldown_wait(&self, trace: &RouteTrace, now_ms: u64) -> Option<u64> {
        trace
            .rejected
            .iter()
            .filter(|r| r.reason == RejectReason::CoolingDown)
            .filter_map(|r| kit_router::cooldown::find(&self.cooldowns, &r.candidate_id))
            .map(|state| state.until_ms.saturating_sub(now_ms))
            .filter(|wait| *wait > 0)
            .min()
            .filter(|wait| *wait <= self.max_wait_ms)
    }

    /// Chama a LLM pelo candidato que o [`RoutePolicy`] escolher, com retry/fallback/cooldown.
    ///
    /// Termina sempre: cada falha entra na história da requisição e a política tem teto de
    /// tentativas; esperas por cooldown são limitadas a [`HARD_MAX_ATTEMPTS`] e a `max_wait_ms`.
    ///
    /// # Errors
    ///
    /// [`ByokError::Blocked`] no primeiro bloqueio SSRF (sem retry nem fallback) ou
    /// [`ByokError::Route`] quando o roteador encerra a requisição.
    pub async fn call(&mut self, prompt: &Prompt) -> Result<RoutedReply, ByokError> {
        let mut history: Vec<AttemptRecord> = Vec::new();
        let mut attempts: Vec<AttemptLog> = Vec::new();
        let mut not_before: BTreeMap<String, u64> = BTreeMap::new();
        let mut waits = 0_u32;
        loop {
            let now = self.clock.now_ms();
            let decision = match self.policy.decide(&self.context(prompt, &history, now)) {
                Ok(decision) => decision,
                Err(route) => {
                    if let RouteError::NoEligibleCandidate { trace } = &route
                        && waits < HARD_MAX_ATTEMPTS
                        && let Some(wait) = self.cooldown_wait(trace, now)
                    {
                        waits += 1;
                        self.clock.sleep(wait).await;
                        continue;
                    }
                    return Err(ByokError::Route { route, attempts });
                }
            };
            let id = decision.candidate.id.clone();
            if let Some(&at) = not_before.get(&id)
                && at > now
            {
                self.clock.sleep(at - now).await;
            }
            let Some(provider) = self.providers.get(&id) else {
                return Err(ByokError::Config(format!("candidato {id} sem provider")));
            };
            let request = prompt.request_for(provider, &decision.candidate, self.max_output_tokens);
            match provider.complete(request).await {
                Ok(response) => {
                    self.policy.register_success(&mut self.cooldowns, &id);
                    if let Some(budget) = &mut self.budget_remaining_micros {
                        *budget = budget.saturating_sub(decision.estimated_cost_micros);
                    }
                    return Ok(RoutedReply {
                        response,
                        decision,
                        attempts,
                    });
                }
                Err(error) => {
                    let class = classify(&error);
                    attempts.push(AttemptLog {
                        candidate_id: id.clone(),
                        class,
                        message: error.to_string(),
                    });
                    if let ProviderError::Blocked(message) = &error {
                        // Não-retryável e não-fallback: nem cooldown, nem outro candidato.
                        return Err(ByokError::Blocked {
                            candidate_id: id,
                            message: message.clone(),
                            attempts,
                        });
                    }
                    let record = AttemptRecord {
                        candidate_id: id.clone(),
                        error: class,
                        retry_after_ms: error.retry_after().map(duration_ms),
                    };
                    let failed_at = self.clock.now_ms();
                    let delay =
                        self.policy
                            .register_failure(&mut self.cooldowns, &record, failed_at);
                    not_before.insert(id, failed_at.saturating_add(delay));
                    history.push(record);
                }
            }
        }
    }
}

// ───────────────────────── judge ─────────────────────────

/// Rubric e limites do judge.
#[derive(Debug, Clone, PartialEq)]
pub struct JudgeConfig {
    /// Rubric versionada.
    pub rubric: Rubric,
    /// Limites de aprovação.
    pub thresholds: JudgeThresholds,
}

/// Valida a resposta do judge (estrito) e calcula a decisão determinística.
///
/// # Errors
///
/// [`JudgeError`] explícito para JSON inválido/fora do schema/rubric divergente — nunca nota
/// silenciosa.
pub fn evaluate_judge_reply(
    raw: &str,
    judge: &JudgeConfig,
) -> Result<(JudgeVerdict, EvaluationOutcome), JudgeError> {
    let verdict = JudgeVerdict::parse_strict(strip_fences(raw), &judge.rubric)?;
    let outcome = verdict.evaluate(&judge.rubric, &judge.thresholds);
    Ok((verdict, outcome))
}

/// Resultado do judge.
#[derive(Debug, Clone, PartialEq)]
pub enum JudgeReport {
    /// Veredito válido e decisão calculada.
    Evaluated {
        /// Veredito validado.
        verdict: JudgeVerdict,
        /// Decisão determinística.
        outcome: EvaluationOutcome,
        /// Candidato que julgou.
        candidate_id: String,
    },
    /// O judge respondeu fora do contrato.
    Invalid(JudgeError),
    /// Não foi possível chamar o judge (roteamento/bloqueio).
    Unavailable(String),
}

/// Avaliação do relatório final. Não altera o run (a pesquisa já está `Done`).
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    /// Checagens determinísticas (citações e tamanho).
    pub programmatic: ProgrammaticReport,
    /// Judge, se configurado.
    pub judge: Option<JudgeReport>,
    /// Aprovado: checagens passaram **e** (sem judge ou judge `Evaluated` com `accepted`). Judge
    /// inválido/indisponível reprova — nunca vira aprovação silenciosa.
    pub accepted: bool,
}

// ───────────────────────── busca e laço ─────────────────────────

/// Busca na web do modo BYOK (o harness não existe aqui).
pub trait Searcher: Send + Sync {
    /// Resultados de `query`.
    ///
    /// # Errors
    ///
    /// Descrição da falha (vira `Submission::Error`; a máquina decide o retry).
    fn search(&self, query: &str) -> impl Future<Output = Result<Vec<Hit>, String>> + Send;
}

/// Um passo do laço (auditoria; sem segredos).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum StepRecord {
    /// Busca respondida.
    Searched {
        /// Consulta.
        query: String,
        /// Quantos resultados.
        hits: usize,
    },
    /// Busca falhou (submetida como erro).
    SearchFailed {
        /// Consulta.
        query: String,
        /// Motivo.
        error: String,
    },
    /// LLM respondeu e a resposta foi submetida.
    LlmAnswered {
        /// `gap_check`/`synthesis`.
        label: &'static str,
        /// Candidato que respondeu.
        candidate_id: String,
        /// Motivo da escolha.
        reason: RouteReason,
        /// Falhas antes do sucesso.
        failed_attempts: usize,
    },
    /// Falha submetida à máquina como `Submission::Error` (saída não-JSON, checagem reprovada ou
    /// rota sem candidato/tentativas esgotadas).
    LlmRejected {
        /// `gap_check`/`synthesis`.
        label: &'static str,
        /// Motivo.
        error: String,
    },
}

/// Resultado de um run BYOK.
#[derive(Debug, Clone, PartialEq)]
pub struct ByokOutcome {
    /// Situação final (`Done` ou `Failed`).
    pub status: Status,
    /// Passos executados.
    pub steps: Vec<StepRecord>,
    /// Avaliação (só quando `Done`).
    pub evaluation: Option<Evaluation>,
}

/// Limite padrão de passos do laço.
pub const DEFAULT_MAX_STEPS: usize = 500;

/// Teto padrão do relatório (bytes) nas checagens programáticas.
pub const DEFAULT_MAX_REPORT_BYTES: usize = 200_000;

/// Dirige um [`HarnessDriver`] até o fim resolvendo as tarefas localmente.
#[derive(Debug)]
pub struct ByokRunner<S, P, C = SystemClock> {
    searcher: S,
    router: LlmRouter<P, C>,
    judge: Option<JudgeConfig>,
    max_steps: usize,
    max_report_bytes: usize,
}

impl<S: Searcher, P: LlmProvider, C: Clock> ByokRunner<S, P, C> {
    /// Runner sem judge.
    #[must_use]
    pub fn new(searcher: S, router: LlmRouter<P, C>) -> Self {
        Self {
            searcher,
            router,
            judge: None,
            max_steps: DEFAULT_MAX_STEPS,
            max_report_bytes: DEFAULT_MAX_REPORT_BYTES,
        }
    }

    /// Liga o judge pontual (só avalia o relatório final).
    #[must_use]
    pub fn with_judge(mut self, judge: JudgeConfig) -> Self {
        self.judge = Some(judge);
        self
    }

    /// Limite de passos do laço.
    #[must_use]
    pub fn with_max_steps(mut self, max: usize) -> Self {
        self.max_steps = max.max(1);
        self
    }

    /// Teto de bytes do relatório nas checagens programáticas.
    #[must_use]
    pub fn with_max_report_bytes(mut self, max: usize) -> Self {
        self.max_report_bytes = max;
        self
    }

    /// O roteador (cooldowns, orçamento, relógio).
    #[must_use]
    pub fn router(&self) -> &LlmRouter<P, C> {
        &self.router
    }

    /// Inicia a pesquisa e a leva até `Done`/`Failed`.
    ///
    /// # Errors
    ///
    /// Erros fatais ([`ByokError::is_fatal`]): log/driver, bloqueio SSRF, aborto do roteador ou
    /// limite de passos. O log fica consistente; [`ByokRunner::resume`] continua de onde parou.
    pub async fn run<F, Pe, St>(
        &mut self,
        driver: &mut HarnessDriver<F, Pe, St>,
        question: &str,
        cfg: ResearchConfig,
        at: DateTime<Utc>,
    ) -> Result<ByokOutcome, ByokError>
    where
        F: Fetcher + Sync,
        Pe: Persister,
        St: EventStore + Send + 'static,
    {
        let status = driver.start(question, cfg, at).await?;
        self.drive(driver, status).await
    }

    /// Continua uma pesquisa já iniciada (por exemplo, reaberta do log após um bloqueio).
    ///
    /// # Errors
    ///
    /// Os de [`ByokRunner::run`].
    pub async fn resume<F, Pe, St>(
        &mut self,
        driver: &mut HarnessDriver<F, Pe, St>,
    ) -> Result<ByokOutcome, ByokError>
    where
        F: Fetcher + Sync,
        Pe: Persister,
        St: EventStore + Send + 'static,
    {
        let status = driver.status().await?;
        self.drive(driver, status).await
    }

    async fn drive<F, Pe, St>(
        &mut self,
        driver: &mut HarnessDriver<F, Pe, St>,
        mut status: Status,
    ) -> Result<ByokOutcome, ByokError>
    where
        F: Fetcher + Sync,
        Pe: Persister,
        St: EventStore + Send + 'static,
    {
        let mut steps = Vec::new();
        for _ in 0..self.max_steps {
            let task = match &status {
                Status::Waiting { tasks } => tasks.first().cloned().ok_or(ByokError::Stuck)?,
                Status::Done { report } => {
                    let evaluation = self.evaluate(driver, report).await;
                    return Ok(ByokOutcome {
                        status,
                        steps,
                        evaluation: Some(evaluation),
                    });
                }
                Status::Failed { .. } => {
                    return Ok(ByokOutcome {
                        status,
                        steps,
                        evaluation: None,
                    });
                }
            };
            let submission = self.resolve(&task, &mut steps).await?;
            status = driver.submit(submission).await?;
        }
        Err(ByokError::StepLimit(self.max_steps))
    }

    async fn resolve(
        &mut self,
        task: &Task,
        steps: &mut Vec<StepRecord>,
    ) -> Result<Submission, ByokError> {
        let task_id = task.task_id().to_owned();
        match task {
            Task::Search { query, .. } => Ok(match self.searcher.search(query).await {
                Ok(hits) => {
                    steps.push(StepRecord::Searched {
                        query: query.clone(),
                        hits: hits.len(),
                    });
                    Submission::Search { task_id, hits }
                }
                Err(error) => {
                    steps.push(StepRecord::SearchFailed {
                        query: query.clone(),
                        error: error.clone(),
                    });
                    Submission::Error { task_id, error }
                }
            }),
            Task::Llm { request, .. } => {
                let prompt = research_prompt(request);
                let reply = match self.router.call(&prompt).await {
                    Ok(reply) => reply,
                    Err(error) if error.is_fatal() => return Err(error),
                    Err(error) => {
                        return Ok(reject(steps, &prompt, task_id, error.to_string()));
                    }
                };
                let Some(output) = extract_json(&reply.response.text()) else {
                    return Ok(reject(
                        steps,
                        &prompt,
                        task_id,
                        "a saída da LLM não é um objeto JSON".to_owned(),
                    ));
                };
                if let ResearchRequest::Synthesize { evidence, .. } = request
                    && let Some(report) = output.get("report").and_then(Value::as_str)
                {
                    let checks =
                        run_programmatic_checks(report, evidence.len(), self.max_report_bytes);
                    if !checks.all_passed() {
                        let detail: Vec<String> = checks
                            .failures()
                            .map(|c| format!("{}: {}", c.id, c.detail))
                            .collect();
                        return Ok(reject(
                            steps,
                            &prompt,
                            task_id,
                            format!("checagens programáticas reprovaram: {}", detail.join("; ")),
                        ));
                    }
                }
                steps.push(StepRecord::LlmAnswered {
                    label: prompt.label,
                    candidate_id: reply.decision.candidate.id.clone(),
                    reason: reply.decision.reason,
                    failed_attempts: reply.attempts.len(),
                });
                Ok(Submission::Llm { task_id, output })
            }
        }
    }

    async fn evaluate<F, Pe, St>(
        &mut self,
        driver: &HarnessDriver<F, Pe, St>,
        report: &str,
    ) -> Evaluation
    where
        F: Fetcher + Sync,
        Pe: Persister,
        St: EventStore + Send + 'static,
    {
        let state = driver.state();
        let programmatic =
            run_programmatic_checks(report, state.evidence.len(), self.max_report_bytes);
        let judge = match self.judge.clone() {
            None => None,
            Some(config) => {
                let prompt = judge_prompt(&config.rubric, &state.question, report, &state.evidence);
                Some(match self.router.call(&prompt).await {
                    Err(error) => JudgeReport::Unavailable(error.to_string()),
                    Ok(reply) => match evaluate_judge_reply(&reply.response.text(), &config) {
                        Ok((verdict, outcome)) => JudgeReport::Evaluated {
                            verdict,
                            outcome,
                            candidate_id: reply.decision.candidate.id,
                        },
                        Err(error) => JudgeReport::Invalid(error),
                    },
                })
            }
        };
        let judge_ok = match &judge {
            None => true,
            Some(JudgeReport::Evaluated { outcome, .. }) => outcome.accepted,
            Some(JudgeReport::Invalid(_) | JudgeReport::Unavailable(_)) => false,
        };
        Evaluation {
            accepted: programmatic.all_passed() && judge_ok,
            programmatic,
            judge,
        }
    }
}

fn reject(
    steps: &mut Vec<StepRecord>,
    prompt: &Prompt,
    task_id: String,
    error: String,
) -> Submission {
    steps.push(StepRecord::LlmRejected {
        label: prompt.label,
        error: error.clone(),
    });
    Submission::Error { task_id, error }
}

/// `true` se a pesquisa ainda não começou (útil para escolher entre `run` e `resume`).
#[must_use]
pub fn not_started<F, Pe, St>(driver: &HarnessDriver<F, Pe, St>) -> bool
where
    F: Fetcher + Sync,
    Pe: Persister,
    St: EventStore + Send + 'static,
{
    driver.state().phase == Phase::Idle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_is_policy_denied_never_retryable_and_aborts_the_router() {
        let class = classify(&ProviderError::Blocked("ip privado".into()));
        assert_eq!(class, ErrorClass::PolicyDenied);
        assert!(!class.is_retryable());
        assert!(!class.marks_unhealthy(), "bloqueio não é falha de saúde");
        assert!(RoutePolicy::v1().fallback.is_abort(class), "sem fallback");
    }

    #[test]
    fn classification_table() {
        let cases = [
            (
                ProviderError::RateLimited {
                    status: 429,
                    retry_after: None,
                    message: String::new(),
                },
                ErrorClass::RateLimited,
            ),
            (
                ProviderError::Server {
                    status: 503,
                    message: String::new(),
                },
                ErrorClass::Server,
            ),
            (
                ProviderError::Transport(String::new()),
                ErrorClass::Transport,
            ),
            (ProviderError::Timeout(String::new()), ErrorClass::Timeout),
            (
                ProviderError::BadRequest {
                    status: 408,
                    message: String::new(),
                },
                ErrorClass::Timeout,
            ),
            (
                ProviderError::BadRequest {
                    status: 400,
                    message: String::new(),
                },
                ErrorClass::BadRequest,
            ),
            (ProviderError::Config(String::new()), ErrorClass::BadRequest),
            (
                ProviderError::Auth {
                    status: 401,
                    message: String::new(),
                },
                ErrorClass::Auth,
            ),
            (ProviderError::Protocol(String::new()), ErrorClass::Contract),
            (
                ProviderError::Unsupported(String::new()),
                ErrorClass::Unknown,
            ),
        ];
        for (error, class) in cases {
            assert_eq!(classify(&error), class, "{error:?}");
            // A classe e o `is_retryable` do kit-llm concordam.
            assert_eq!(class.is_retryable(), error.is_retryable(), "{error:?}");
        }
    }

    #[test]
    fn extract_json_accepts_fences_and_surrounding_text_but_not_garbage() {
        assert_eq!(extract_json(r#"{"a":1}"#), Some(json!({"a": 1})));
        assert_eq!(
            extract_json("```json\n{\"a\":1}\n```"),
            Some(json!({"a": 1}))
        );
        assert_eq!(
            extract_json("Aqui está: {\"a\": [1]} pronto."),
            Some(json!({"a": [1]}))
        );
        assert_eq!(extract_json("[1,2]"), None, "só objeto");
        assert_eq!(extract_json("nada"), None);
        assert_eq!(extract_json("} {"), None);
    }

    #[test]
    fn research_prompts_carry_numbered_sources_and_strict_schemas() {
        let evidence = vec![Evidence {
            url: "https://a.example/1".into(),
            title: Some("A".into()),
            text: "texto A".into(),
        }];
        let p = research_prompt(&ResearchRequest::Synthesize {
            question: "q?".into(),
            evidence,
        });
        assert_eq!(p.task, TaskKind::Deep);
        assert!(p.user.contains("[1] A — https://a.example/1\ntexto A"));
        let schema = p.schema.clone().unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(gap_check_schema()["additionalProperties"], false);
        assert!(p.estimated_input_tokens() > 0);
    }
}
