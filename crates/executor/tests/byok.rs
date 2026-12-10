//! Modo BYOK ponta a ponta, sem rede: providers em memória, relógio falso e fetcher falso.
//!
//! Cobre: seleção de rota pelo `RoutePolicy`, cooldown/retry/fallback, `ProviderError::Blocked`
//! como aborto (sem retry, sem fallback, sem cooldown), avaliação do `JudgeVerdict` e o laço
//! completo `start → search → fetch → gap_check → synthesis → persist → judge`.

// Dublês de teste fora de `#[test]` (mesma convenção de `crates/web/tests/binary.rs`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chieko_executor::byok::{
    ByokError, ByokProvider, ByokRunner, Clock, JudgeConfig, JudgeReport, LlmRouter, Prompt,
    Searcher, StepRecord, TASK_METADATA_KEY, classify, evaluate_judge_reply, research_prompt,
};
use chieko_executor::{HarnessDriver, Persister, Status};
use chieko_research::{
    Evidence, Hit, LlmRequest as ResearchRequest, PersistOp, Phase, ResearchConfig,
};
use chrono::{DateTime, Utc};
use kit_fsm::MemoryStore;
use kit_llm::{
    AnthropicAdapter, AuthScheme, Capabilities, CapabilityTable, ContentPart, FinishReason,
    HttpConfig, LlmEventStream, LlmProvider, LlmRequest, LlmResponse, ModelId, OpenAiApi,
    OpenAiWireAdapter, OutputFormat, ProviderError, ProviderId, Secret,
};
use kit_router::{
    AttemptRecord, ErrorClass, JudgeError, JudgeThresholds, Locality, ModelCandidate, PrivacyClass,
    RouteContext, RouteError, RoutePolicy, RouteReason, Rubric, RubricCriterion, TaskKind,
};
use kit_web_fetch::{ContentKind, FetchError, Fetched, Fetcher};
use serde_json::{Value, json};

// ───────────────────────── dublês ─────────────────────────

/// Relógio falso: `sleep` só avança o tempo e registra a espera.
#[derive(Clone, Default)]
struct FakeClock {
    now: Arc<AtomicU64>,
    sleeps: Arc<Mutex<Vec<u64>>>,
}

impl FakeClock {
    fn sleeps(&self) -> Vec<u64> {
        self.sleeps.lock().unwrap().clone()
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    fn sleep(&self, ms: u64) -> impl Future<Output = ()> + Send {
        self.sleeps.lock().unwrap().push(ms);
        self.now.fetch_add(ms, Ordering::SeqCst);
        async {}
    }
}

/// Como o provider falso responde a cada chamada.
#[derive(Clone)]
enum Reply {
    /// Texto fixo.
    Text(String),
    /// Erro.
    Fail(fn() -> ProviderError),
    /// Responde conforme o rótulo do prompt (`gap_check`/`synthesis`/`judge`).
    Research,
}

/// Provider em memória: segue um roteiro de respostas (e depois repete a última).
struct Scripted {
    id: &'static str,
    script: Mutex<VecDeque<Reply>>,
    last: Mutex<Option<Reply>>,
    caps: Capabilities,
    calls: AtomicUsize,
    seen: Mutex<Vec<LlmRequest>>,
    /// Relatórios devolvidos em ordem para `synthesis` (o último se repete).
    reports: Mutex<VecDeque<String>>,
}

impl Scripted {
    fn new(id: &'static str, script: Vec<Reply>) -> Self {
        Self {
            id,
            script: Mutex::new(script.into()),
            last: Mutex::new(None),
            caps: Capabilities::text_agent(),
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            reports: Mutex::new(VecDeque::from(["X funciona assim [1].".to_owned()])),
        }
    }

    fn with_caps(mut self, caps: Capabilities) -> Self {
        self.caps = caps;
        self
    }

    fn with_reports(self, reports: &[&str]) -> Self {
        *self.reports.lock().unwrap() = reports.iter().map(|r| (*r).to_owned()).collect();
        self
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn next_reply(&self) -> Reply {
        let mut script = self.script.lock().unwrap();
        let mut last = self.last.lock().unwrap();
        if let Some(reply) = script.pop_front() {
            *last = Some(reply.clone());
            return reply;
        }
        last.clone().unwrap_or(Reply::Research)
    }

    fn research_answer(&self, request: &LlmRequest) -> String {
        match request.metadata.get(TASK_METADATA_KEY).map(String::as_str) {
            Some("gap_check") => json!({"need_more": false, "questions": []}).to_string(),
            Some("synthesis") => {
                let mut reports = self.reports.lock().unwrap();
                let report = if reports.len() > 1 {
                    reports.pop_front().unwrap()
                } else {
                    reports.front().cloned().unwrap()
                };
                json!({"report": report}).to_string()
            }
            Some("judge") => judge_json(0.9, "pass"),
            other => panic!("prompt sem rótulo conhecido: {other:?}"),
        }
    }
}

fn text_response(text: String) -> LlmResponse {
    LlmResponse {
        output: vec![ContentPart::Text { text }],
        finish_reason: FinishReason::Stop,
        ..LlmResponse::default()
    }
}

impl LlmProvider for Scripted {
    fn id(&self) -> ProviderId {
        ProviderId::new(self.id)
    }

    fn capabilities(&self, _model: &ModelId) -> Capabilities {
        self.caps
    }

    fn complete(
        &self,
        request: LlmRequest,
    ) -> impl Future<Output = Result<LlmResponse, ProviderError>> + Send {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let result = match self.next_reply() {
            Reply::Text(text) => Ok(text_response(text)),
            Reply::Fail(make) => Err(make()),
            Reply::Research => Ok(text_response(self.research_answer(&request))),
        };
        self.seen.lock().unwrap().push(request);
        async move { result }
    }

    async fn stream(&self, _request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        Err(ProviderError::Unsupported("stream".into()))
    }
}

/// `Arc<Scripted>` também é provider (para inspecionar depois de usar no roteador).
struct Shared(Arc<Scripted>);

impl LlmProvider for Shared {
    fn id(&self) -> ProviderId {
        self.0.id()
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        self.0.capabilities(model)
    }

    fn complete(
        &self,
        request: LlmRequest,
    ) -> impl Future<Output = Result<LlmResponse, ProviderError>> + Send {
        self.0.complete(request)
    }

    fn stream(
        &self,
        request: LlmRequest,
    ) -> impl Future<Output = Result<LlmEventStream, ProviderError>> + Send {
        self.0.stream(request)
    }
}

fn blocked() -> ProviderError {
    ProviderError::Blocked("base_url aponta para endereço privado/reservado".into())
}

fn rate_limited() -> ProviderError {
    ProviderError::RateLimited {
        status: 429,
        retry_after: Some(Duration::from_secs(60)),
        message: "slow down".into(),
    }
}

fn timeout() -> ProviderError {
    ProviderError::Timeout("primeiro byte".into())
}

fn server() -> ProviderError {
    ProviderError::Server {
        status: 503,
        message: "indisponível".into(),
    }
}

fn bad_request() -> ProviderError {
    ProviderError::BadRequest {
        status: 400,
        message: "schema".into(),
    }
}

fn candidate(id: &str, locality: Locality, priority: u32) -> ModelCandidate {
    ModelCandidate {
        id: id.to_owned(),
        provider: "fake".to_owned(),
        model: format!("model-{id}"),
        locality,
        priority,
        context_window: 200_000,
        input_cost_per_1k_micros: 100,
        output_cost_per_1k_micros: 400,
        latency_p95_ms: 1_000,
        tasks: BTreeSet::new(),
        capabilities: BTreeSet::new(),
        enabled: true,
    }
}

type Router = LlmRouter<Shared, FakeClock>;

fn router(entries: &[(ModelCandidate, &Arc<Scripted>)]) -> Router {
    let mut r = LlmRouter::new(RoutePolicy::v1(), FakeClock::default());
    for (c, p) in entries {
        r = r.with_candidate(c.clone(), Shared(Arc::clone(p))).unwrap();
    }
    r
}

fn gap_prompt() -> Prompt {
    research_prompt(&ResearchRequest::GapCheck {
        question: "q?".into(),
        evidence: vec![Evidence {
            url: "https://a.example/1".into(),
            title: Some("A".into()),
            text: "texto".into(),
        }],
    })
}

// ───────────────────────── seleção de rota ─────────────────────────

#[tokio::test]
async fn route_policy_picks_the_lowest_priority_candidate_and_sets_the_model() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Research]));
    let b = Arc::new(Scripted::new("b", vec![Reply::Research]));
    let mut r = router(&[
        (candidate("b", Locality::Cloud, 2), &b),
        (candidate("a", Locality::Cloud, 1), &a),
    ]);
    let reply = r.call(&gap_prompt()).await.unwrap();
    assert_eq!(reply.decision.candidate.id, "a");
    assert_eq!(reply.decision.reason, RouteReason::FirstAttempt);
    assert_eq!(reply.decision.trace.eligible, ["a", "b"]);
    assert_eq!((a.calls(), b.calls()), (1, 0));
    assert_eq!(a.seen.lock().unwrap()[0].model.as_str(), "model-a");
}

#[tokio::test]
async fn local_only_never_calls_a_cloud_candidate_even_if_preferred() {
    let cloud = Arc::new(Scripted::new("cloud", vec![Reply::Research]));
    let local = Arc::new(Scripted::new("local", vec![Reply::Research]));
    let mut r = router(&[
        (candidate("cloud", Locality::Cloud, 1), &cloud),
        (candidate("local", Locality::Local, 9), &local),
    ])
    .with_privacy(PrivacyClass::LocalOnly);
    let reply = r.call(&gap_prompt()).await.unwrap();
    assert_eq!(reply.decision.candidate.id, "local");
    assert_eq!(cloud.calls(), 0);
}

#[tokio::test]
async fn budget_is_charged_and_an_exhausted_budget_is_an_explicit_route_error() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Research]));
    let mut r = router(&[(candidate("a", Locality::Cloud, 1), &a)]).with_budget_micros(5_000);
    let reply = r.call(&gap_prompt()).await.unwrap();
    let left = r.budget_remaining_micros().unwrap();
    assert_eq!(left, 5_000 - reply.decision.estimated_cost_micros);

    let mut broke = router(&[(candidate("a", Locality::Cloud, 1), &a)]).with_budget_micros(1);
    let err = broke.call(&gap_prompt()).await.unwrap_err();
    assert!(
        matches!(
            err,
            ByokError::Route {
                route: RouteError::NoEligibleCandidate { .. },
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(a.calls(), 1, "sem orçamento o provider nem é chamado");
}

#[tokio::test]
async fn output_format_follows_declared_capabilities_and_unknown_never_enables_strict() {
    let strict = Arc::new(Scripted::new("s", vec![Reply::Research]));
    let unknown =
        Arc::new(Scripted::new("u", vec![Reply::Research]).with_caps(Capabilities::unknown()));
    router(&[(candidate("s", Locality::Cloud, 1), &strict)])
        .call(&gap_prompt())
        .await
        .unwrap();
    router(&[(candidate("u", Locality::Cloud, 1), &unknown)])
        .call(&gap_prompt())
        .await
        .unwrap();

    let sent = strict.seen.lock().unwrap()[0].clone();
    match &sent.output_format {
        OutputFormat::JsonSchema {
            name,
            schema,
            strict,
        } => {
            assert_eq!(name, "gap_check");
            assert!(strict);
            assert_eq!(schema["additionalProperties"], false);
        }
        other => panic!("esperava JsonSchema, veio {other:?}"),
    }
    assert_eq!(sent.messages.len(), 2, "system + user");
    assert_eq!(
        unknown.seen.lock().unwrap()[0].output_format,
        OutputFormat::Text
    );
}

// ───────────────────────── cooldown, retry e fallback ─────────────────────────

#[tokio::test]
async fn rate_limit_opens_a_cooldown_and_fails_over_without_waiting() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Fail(rate_limited)]));
    let b = Arc::new(Scripted::new("b", vec![Reply::Research]));
    let mut r = router(&[
        (candidate("a", Locality::Cloud, 1), &a),
        (candidate("b", Locality::Cloud, 2), &b),
    ]);
    let reply = r.call(&gap_prompt()).await.unwrap();
    assert_eq!(reply.decision.candidate.id, "b");
    assert_eq!(reply.decision.reason, RouteReason::Failover);
    assert_eq!(reply.attempts.len(), 1);
    assert_eq!(reply.attempts[0].class, ErrorClass::RateLimited);

    let cooldown = &r.cooldowns()[0];
    assert_eq!(cooldown.candidate_id, "a");
    assert_eq!(cooldown.consecutive_failures, 1);
    assert!(cooldown.until_ms > 0);
    assert!(r.clock().sleeps().is_empty(), "failover não espera");
}

#[tokio::test]
async fn a_single_candidate_waits_out_its_cooldown_then_retries_and_success_clears_it() {
    let a = Arc::new(Scripted::new(
        "a",
        vec![Reply::Fail(timeout), Reply::Research],
    ));
    let mut r = router(&[(candidate("a", Locality::Cloud, 1), &a)]);
    let reply = r.call(&gap_prompt()).await.unwrap();

    assert_eq!(reply.decision.reason, RouteReason::RetrySameCandidate);
    assert_eq!(a.calls(), 2);
    let policy = RoutePolicy::v1();
    assert_eq!(
        r.clock().sleeps(),
        [policy.fallback.cooldown_ms(1)],
        "esperou exatamente o cooldown (que já cobre o backoff de retry)"
    );
    assert!(r.cooldowns().is_empty(), "sucesso remove o cooldown");
}

#[tokio::test]
async fn a_cooldown_longer_than_max_wait_is_not_waited() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Fail(server)]));
    let mut r = router(&[(candidate("a", Locality::Cloud, 1), &a)]).with_max_wait_ms(1_000);
    let err = r.call(&gap_prompt()).await.unwrap_err();
    assert!(
        matches!(&err, ByokError::Route { route: RouteError::NoEligibleCandidate { .. }, attempts } if attempts.len() == 1),
        "{err:?}"
    );
    assert!(r.clock().sleeps().is_empty());
    assert!(
        !err.is_fatal(),
        "sem candidato agora: a máquina decide o retry"
    );
}

#[tokio::test]
async fn persistent_transient_failures_terminate_within_the_policy_attempt_limit() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Fail(server)]));
    let b = Arc::new(Scripted::new("b", vec![Reply::Fail(server)]));
    let mut r = router(&[
        (candidate("a", Locality::Cloud, 1), &a),
        (candidate("b", Locality::Cloud, 2), &b),
    ]);
    let err = r.call(&gap_prompt()).await.unwrap_err();
    let max = RoutePolicy::v1().fallback.effective_max_attempts() as usize;
    assert!(
        a.calls() + b.calls() <= max,
        "{} chamadas",
        a.calls() + b.calls()
    );
    assert!(matches!(err, ByokError::Route { .. }), "{err:?}");
}

#[tokio::test]
async fn bad_request_aborts_without_fallback() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Fail(bad_request)]));
    let b = Arc::new(Scripted::new("b", vec![Reply::Research]));
    let mut r = router(&[
        (candidate("a", Locality::Cloud, 1), &a),
        (candidate("b", Locality::Cloud, 2), &b),
    ]);
    let err = r.call(&gap_prompt()).await.unwrap_err();
    assert!(
        matches!(
            &err,
            ByokError::Route {
                route: RouteError::Aborted {
                    class: ErrorClass::BadRequest,
                    ..
                },
                ..
            }
        ),
        "{err:?}"
    );
    assert!(err.is_fatal());
    assert_eq!(b.calls(), 0);
}

// ───────────────────────── ProviderError::Blocked ─────────────────────────

#[tokio::test]
async fn blocked_is_neither_retried_nor_failed_over_nor_cooled_down() {
    let a = Arc::new(Scripted::new("a", vec![Reply::Fail(blocked)]));
    let b = Arc::new(Scripted::new("b", vec![Reply::Research]));
    let mut r = router(&[
        (candidate("a", Locality::Cloud, 1), &a),
        (candidate("b", Locality::Cloud, 2), &b),
    ]);
    let err = r.call(&gap_prompt()).await.unwrap_err();
    let ByokError::Blocked {
        candidate_id,
        attempts,
        ..
    } = &err
    else {
        panic!("esperava Blocked, veio {err:?}");
    };
    assert_eq!(candidate_id, "a");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].class, ErrorClass::PolicyDenied);
    assert_eq!((a.calls(), b.calls()), (1, 0), "sem retry e sem fallback");
    assert!(r.cooldowns().is_empty(), "bloqueio não é falha de saúde");
    assert!(r.clock().sleeps().is_empty(), "nada de backoff");
    assert!(err.is_fatal());
}

#[test]
fn the_route_policy_itself_aborts_after_a_blocked_attempt() {
    // Defesa em profundidade: mesmo se alguém registrar o bloqueio na história, a política aborta.
    let context = RouteContext {
        task: TaskKind::Quick,
        privacy: PrivacyClass::Any,
        estimated_input_tokens: 10,
        max_output_tokens: 10,
        budget_remaining_micros: None,
        max_latency_ms: None,
        required_capabilities: BTreeSet::new(),
        candidates: vec![
            candidate("a", Locality::Cloud, 1),
            candidate("b", Locality::Cloud, 2),
        ],
        cooldowns: Vec::new(),
        history: vec![AttemptRecord {
            candidate_id: "a".into(),
            error: classify(&blocked()),
            retry_after_ms: None,
        }],
        now_ms: 0,
    };
    let err = RoutePolicy::v1().decide(&context).unwrap_err();
    assert!(matches!(
        err,
        RouteError::Aborted {
            class: ErrorClass::PolicyDenied,
            ..
        }
    ));
    assert!(!err.is_retryable());
}

#[tokio::test]
async fn a_real_adapter_pointed_at_loopback_is_blocked_before_any_socket() {
    // Sem opt-in de loopback a guarda SSRF do kit-llm recusa já na construção (IP literal).
    let config = HttpConfig::new(
        "http://127.0.0.1:9/v1",
        Some(Secret::new("chave-falsa-de-teste")),
        AuthScheme::Header("x-api-key".into()),
    );
    let err = AnthropicAdapter::new("anthropic", &config).unwrap_err();
    assert!(matches!(err, ProviderError::Blocked(_)), "{err:?}");
    assert_eq!(classify(&err), ErrorClass::PolicyDenied);
    assert!(!err.is_retryable());
    assert!(
        !format!("{err}").contains("chave-falsa"),
        "sem segredo na mensagem"
    );
}

#[test]
fn byok_provider_delegates_to_the_real_kit_llm_adapters_without_network() {
    // Só construção + capabilities + montagem da requisição: nenhuma chamada `complete`.
    let openai = OpenAiWireAdapter::openai(
        Secret::new("chave-falsa-de-teste"),
        OpenAiApi::ChatCompletions,
    )
    .unwrap()
    .with_capabilities(CapabilityTable::new().declare(
        "openai",
        "gpt-x",
        Capabilities::text_agent(),
    ));
    let anthropic = AnthropicAdapter::anthropic(Secret::new("chave-falsa-de-teste")).unwrap();
    let providers = [
        ("openai", ByokProvider::from(openai)),
        ("anthropic", ByokProvider::from(anthropic)),
    ];

    let prompt = gap_prompt();
    for (expected_id, provider) in &providers {
        assert_eq!(provider.id().as_str(), *expected_id);
        let mut cand = candidate("c", Locality::Cloud, 1);
        cand.model = "gpt-x".into();
        let request = prompt.request_for(provider, &cand, 512);
        let caps = provider.capabilities(&ModelId::new("gpt-x"));
        if *expected_id == "openai" {
            assert!(caps.json_schema_strict.is_supported(), "tabela declarada");
            assert!(matches!(
                request.output_format,
                OutputFormat::JsonSchema { strict: true, .. }
            ));
        } else {
            // Sem tabela declarada tudo é `Unknown`: nunca liga JSON estrito.
            assert!(!caps.json_schema_strict.is_supported());
            assert_eq!(request.output_format, OutputFormat::Text);
        }
        assert_eq!(request.max_output_tokens, Some(512));
        assert!(
            !format!("{provider:?}").contains("chave-falsa"),
            "Debug sem segredo"
        );
    }
}

// ───────────────────────── judge ─────────────────────────

fn rubric() -> Rubric {
    Rubric {
        version: "research/1".into(),
        criteria: vec![
            RubricCriterion {
                id: "factuality".into(),
                description: "afirmações sustentadas pelas fontes".into(),
                required: true,
                weight_milli: 700,
            },
            RubricCriterion {
                id: "clarity".into(),
                description: "texto claro".into(),
                required: false,
                weight_milli: 300,
            },
        ],
    }
}

fn judge() -> JudgeConfig {
    JudgeConfig {
        rubric: rubric(),
        thresholds: JudgeThresholds::default(),
    }
}

fn judge_json(score: f64, safety: &str) -> String {
    json!({
        "rubric_version": "research/1",
        "judge_model": "judge-fake",
        "safety": safety,
        "evidence": ["source:1"],
        "scores": [
            {"criterion_id": "factuality", "score": score, "rationale": "sustentado por [1]"},
            {"criterion_id": "clarity", "score": score, "rationale": "claro"}
        ]
    })
    .to_string()
}

#[test]
fn judge_verdict_is_evaluated_deterministically_and_invalid_json_is_an_explicit_error() {
    let (_, ok) = evaluate_judge_reply(&judge_json(0.9, "pass"), &judge()).unwrap();
    assert!(ok.accepted);
    assert!((ok.overall - 0.9).abs() < 1e-9);

    let fenced = format!("```json\n{}\n```", judge_json(0.9, "pass"));
    assert!(evaluate_judge_reply(&fenced, &judge()).unwrap().1.accepted);

    let (_, low) = evaluate_judge_reply(&judge_json(0.3, "pass"), &judge()).unwrap();
    assert!(!low.accepted);
    let (_, unsafe_) = evaluate_judge_reply(&judge_json(1.0, "fail"), &judge()).unwrap();
    assert!(
        !unsafe_.accepted,
        "safety=fail reprova mesmo com nota máxima"
    );

    assert!(matches!(
        evaluate_judge_reply("nota: 10/10", &judge()),
        Err(JudgeError::InvalidJson(_))
    ));
    let mut extra: Value = serde_json::from_str(&judge_json(0.9, "pass")).unwrap();
    extra["verdict"] = json!("aprovado");
    assert!(matches!(
        evaluate_judge_reply(&extra.to_string(), &judge()),
        Err(JudgeError::Schema(_))
    ));
    let mut no_required: Value = serde_json::from_str(&judge_json(0.9, "pass")).unwrap();
    no_required["scores"] = json!([{"criterion_id": "clarity", "score": 1.0, "rationale": "ok"}]);
    assert!(matches!(
        evaluate_judge_reply(&no_required.to_string(), &judge()),
        Err(JudgeError::MissingCriterion(_))
    ));
}

// ───────────────────────── laço ponta a ponta ─────────────────────────

#[derive(Default)]
struct FakeSearch {
    calls: AtomicUsize,
}

impl Searcher for FakeSearch {
    fn search(&self, query: &str) -> impl Future<Output = Result<Vec<Hit>, String>> + Send {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let hits = if query.is_empty() {
            Err("consulta vazia".to_owned())
        } else {
            Ok(vec![
                Hit {
                    url: "https://a.example/1".into(),
                    title: Some("A".into()),
                },
                Hit {
                    url: "https://b.example/2".into(),
                    title: None,
                },
            ])
        };
        async move { hits }
    }
}

struct FakeFetcher(HashMap<&'static str, &'static str>);

impl FakeFetcher {
    fn new() -> Self {
        Self(HashMap::from([
            (
                "https://a.example/1",
                "<title>A</title><main>conteúdo A</main>",
            ),
            (
                "https://b.example/2",
                "<title>B</title><main>conteúdo B</main>",
            ),
        ]))
    }
}

impl Fetcher for FakeFetcher {
    fn fetch(&self, url: &str) -> impl Future<Output = Result<Fetched, FetchError>> + Send {
        let result = match (self.0.get(url), url::Url::parse(url)) {
            (Some(body), Ok(parsed)) => Ok(Fetched {
                url: parsed,
                kind: ContentKind::Html,
                body: (*body).to_owned(),
            }),
            _ => Err(FetchError::InvalidUrl(url.to_owned())),
        };
        async move { result }
    }
}

#[derive(Clone, Default)]
struct Saved(Arc<Mutex<Vec<PersistOp>>>);

impl Persister for Saved {
    fn persist(&self, _run_id: &str, op: &PersistOp) -> Result<(), String> {
        self.0.lock().unwrap().push(op.clone());
        Ok(())
    }
}

fn at() -> DateTime<Utc> {
    "2026-12-09T12:00:00Z".parse().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_byok_run_is_send_and_completes_on_a_multi_thread_runtime() {
    // `tokio::spawn` exige futuro `Send + 'static`: se o laço segurasse algo !Send num `.await`,
    // isto não compilaria (é o uso esperado num servidor/CLI).
    let primary = Arc::new(Scripted::new("primary", vec![Reply::Research]));
    let r = router(&[(candidate("primary", Locality::Cloud, 1), &primary)]);
    let saved = Saved::default();
    let handle = tokio::spawn({
        let saved = saved.clone();
        async move {
            let mut runner = ByokRunner::new(FakeSearch::default(), r).with_judge(judge());
            let mut d = driver(&saved);
            runner
                .run(&mut d, "Como funciona X?", ResearchConfig::default(), at())
                .await
        }
    });
    let outcome = handle.await.unwrap().unwrap();
    assert!(matches!(outcome.status, Status::Done { .. }));
    assert_eq!(saved.0.lock().unwrap().len(), 1);
}

fn driver(saved: &Saved) -> HarnessDriver<FakeFetcher, Saved, MemoryStore> {
    HarnessDriver::open(
        "run-byok",
        MemoryStore::default(),
        FakeFetcher::new(),
        saved.clone(),
    )
    .unwrap()
}

#[tokio::test]
async fn byok_loop_runs_a_whole_research_end_to_end_and_judges_the_report() {
    let primary = Arc::new(Scripted::new(
        "primary",
        vec![Reply::Fail(rate_limited), Reply::Research],
    ));
    let backup = Arc::new(Scripted::new("backup", vec![Reply::Research]));
    let r = router(&[
        (candidate("primary", Locality::Cloud, 1), &primary),
        (candidate("backup", Locality::Cloud, 2), &backup),
    ]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r).with_judge(judge());
    let saved = Saved::default();
    let mut d = driver(&saved);

    let outcome = runner
        .run(&mut d, "Como funciona X?", ResearchConfig::default(), at())
        .await
        .unwrap();

    assert_eq!(
        outcome.status,
        Status::Done {
            report: "X funciona assim [1].".into()
        }
    );
    let persisted = saved.0.lock().unwrap();
    assert_eq!(persisted.len(), 1, "gravado exatamente uma vez");
    assert_eq!(persisted[0].sources.len(), 2, "o executor leu as 2 páginas");

    // gap_check: 429 no primário → failover; synthesis: primário em cooldown → backup de novo.
    let answered: Vec<(&str, &str, RouteReason)> = outcome
        .steps
        .iter()
        .filter_map(|s| match s {
            StepRecord::LlmAnswered {
                label,
                candidate_id,
                reason,
                ..
            } => Some((*label, candidate_id.as_str(), *reason)),
            _ => None,
        })
        .collect();
    assert_eq!(
        answered,
        [
            ("gap_check", "backup", RouteReason::Failover),
            ("synthesis", "backup", RouteReason::FirstAttempt),
        ]
    );
    assert!(matches!(
        outcome.steps[0],
        StepRecord::Searched { hits: 2, .. }
    ));

    let evaluation = outcome.evaluation.unwrap();
    assert!(evaluation.programmatic.all_passed());
    assert!(
        matches!(&evaluation.judge, Some(JudgeReport::Evaluated { outcome, candidate_id, .. })
            if outcome.accepted && candidate_id == "backup"),
        "{:?}",
        evaluation.judge
    );
    assert!(evaluation.accepted);
}

#[tokio::test]
async fn a_report_citing_a_missing_source_is_rejected_by_the_checks_and_retried_by_the_machine() {
    let llm = Arc::new(
        Scripted::new("llm", vec![Reply::Research])
            .with_reports(&["Inventado [9].", "Correto [2]."]),
    );
    let r = router(&[(candidate("llm", Locality::Local, 1), &llm)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r);
    let saved = Saved::default();
    let mut d = driver(&saved);

    let outcome = runner
        .run(&mut d, "q", ResearchConfig::default(), at())
        .await
        .unwrap();
    assert_eq!(
        outcome.status,
        Status::Done {
            report: "Correto [2].".into()
        }
    );
    let rejected: Vec<&str> = outcome
        .steps
        .iter()
        .filter_map(|s| match s {
            StepRecord::LlmRejected { label, error } => {
                assert!(error.contains("citations.bounds"), "{error}");
                Some(*label)
            }
            _ => None,
        })
        .collect();
    assert_eq!(rejected, ["synthesis"]);
    assert_eq!(saved.0.lock().unwrap()[0].report, "Correto [2].");
}

#[tokio::test]
async fn non_json_output_becomes_a_machine_retry_not_a_crash() {
    let llm = Arc::new(Scripted::new(
        "llm",
        vec![
            Reply::Text("não sei responder em JSON".into()),
            Reply::Research,
        ],
    ));
    let r = router(&[(candidate("llm", Locality::Cloud, 1), &llm)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r);
    let saved = Saved::default();
    let mut d = driver(&saved);
    let outcome = runner
        .run(&mut d, "q", ResearchConfig::default(), at())
        .await
        .unwrap();
    assert!(matches!(outcome.status, Status::Done { .. }));
    assert!(matches!(
        &outcome.steps[1],
        StepRecord::LlmRejected { label: "gap_check", error } if error.contains("JSON")
    ));
}

#[tokio::test]
async fn blocked_stops_the_run_without_spending_machine_retries_and_it_can_resume() {
    let llm = Arc::new(Scripted::new("llm", vec![Reply::Fail(blocked)]));
    let r = router(&[(candidate("llm", Locality::Cloud, 1), &llm)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r);
    let saved = Saved::default();
    let mut d = driver(&saved);

    let err = runner
        .run(&mut d, "q", ResearchConfig::default(), at())
        .await
        .unwrap_err();
    assert!(matches!(err, ByokError::Blocked { .. }), "{err:?}");
    assert_eq!(llm.calls(), 1, "um bloqueio, nenhuma repetição");
    assert!(
        matches!(d.state().phase, Phase::Assessing { .. }),
        "a falha não virou EffectFailed: {:?}",
        d.state().phase
    );
    assert!(saved.0.lock().unwrap().is_empty());

    // Depois de corrigir a configuração (outro provider), o mesmo run continua do log.
    let fixed = Arc::new(Scripted::new("fixed", vec![Reply::Research]));
    let mut runner = ByokRunner::new(
        FakeSearch::default(),
        router(&[(candidate("fixed", Locality::Cloud, 1), &fixed)]),
    );
    let outcome = runner.resume(&mut d).await.unwrap();
    assert!(matches!(outcome.status, Status::Done { .. }));
    assert_eq!(saved.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_invalid_judge_reply_fails_the_evaluation_explicitly_but_keeps_the_saved_report() {
    let llm = Arc::new(Scripted::new("llm", vec![Reply::Research]));
    let judge_llm = Arc::new(Scripted::new(
        "judge",
        vec![Reply::Text("ótimo relatório!".into())],
    ));
    let mut judge_candidate = candidate("judge", Locality::Cloud, 1);
    judge_candidate.tasks = BTreeSet::from([TaskKind::Judge]);
    let mut research_candidate = candidate("llm", Locality::Cloud, 1);
    research_candidate.tasks = BTreeSet::from([TaskKind::Quick, TaskKind::Deep]);
    let r = router(&[(research_candidate, &llm), (judge_candidate, &judge_llm)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r).with_judge(judge());
    let saved = Saved::default();
    let mut d = driver(&saved);

    let outcome = runner
        .run(&mut d, "q", ResearchConfig::default(), at())
        .await
        .unwrap();
    assert!(matches!(outcome.status, Status::Done { .. }));
    assert_eq!(judge_llm.calls(), 1, "rota por tarefa: só o judge julga");
    let evaluation = outcome.evaluation.unwrap();
    assert!(matches!(
        evaluation.judge,
        Some(JudgeReport::Invalid(JudgeError::InvalidJson(_)))
    ));
    assert!(
        !evaluation.accepted,
        "judge inválido nunca aprova em silêncio"
    );
    assert_eq!(saved.0.lock().unwrap().len(), 1, "o judge não mexe no run");
}

struct DownSearch(AtomicUsize);

impl Searcher for DownSearch {
    fn search(&self, _query: &str) -> impl Future<Output = Result<Vec<Hit>, String>> + Send {
        self.0.fetch_add(1, Ordering::SeqCst);
        async { Err("busca fora do ar".to_owned()) }
    }
}

#[tokio::test]
async fn a_failing_search_is_submitted_as_an_error_and_the_machine_gives_up_by_its_own_budget() {
    let llm = Arc::new(Scripted::new("llm", vec![Reply::Research]));
    let r = router(&[(candidate("llm", Locality::Cloud, 1), &llm)]);
    let mut runner = ByokRunner::new(DownSearch(AtomicUsize::new(0)), r);
    let saved = Saved::default();
    let mut d = driver(&saved);
    let cfg = ResearchConfig {
        max_retries: 1,
        ..ResearchConfig::default()
    };
    let outcome = runner.run(&mut d, "q", cfg, at()).await.unwrap();
    assert!(
        matches!(outcome.status, Status::Failed { .. }),
        "{:?}",
        outcome.status
    );
    let failures = outcome
        .steps
        .iter()
        .filter(|s| matches!(s, StepRecord::SearchFailed { .. }))
        .count();
    assert_eq!(
        failures, 2,
        "1ª tentativa + 1 retry (max_retries da máquina)"
    );
    assert_eq!(llm.calls(), 0, "sem evidência a LLM nem é chamada");
    assert!(outcome.evaluation.is_none());
}

#[tokio::test]
async fn byok_full_flow_exports_memory_bundle_and_keeps_status_done() {
    let bundle_dir = tempfile::tempdir().unwrap();
    let bundle = bundle_dir.path().join("memory");
    let primary = Arc::new(Scripted::new("primary", vec![Reply::Research]));
    let r = router(&[(candidate("primary", Locality::Local, 1), &primary)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r);
    let saved = Saved::default();

    let exporter = chieko_executor::BundleMemoryExporter::new(&bundle);
    let mut d = driver(&saved).with_memory_exporter(exporter).with_clock(at);
    let outcome = runner
        .run(&mut d, "Como funciona X?", ResearchConfig::default(), at())
        .await
        .unwrap();

    assert_eq!(
        outcome.status,
        Status::Done {
            report: "X funciona assim [1].".into()
        },
        "a exportação não muda o Status"
    );
    assert_eq!(saved.0.lock().unwrap().len(), 1);
    assert_eq!(d.state().phase, Phase::Done);
    assert!(d.state().export_error().is_none(), "exportação concluída");

    // O bundle existe no disco e é derivado do log (sem rede, relógio injetado).
    assert!(bundle.join("index.md").exists());
    assert!(bundle.join("brief.md").exists());
    assert!(bundle.join(chieko_executor::HASH_FILE).exists());
    let index = std::fs::read_to_string(bundle.join("index.md")).unwrap();
    assert!(index.contains("okf_version"), "index: {index}");
}

#[tokio::test]
async fn byok_without_exporter_keeps_the_previous_behaviour() {
    let primary = Arc::new(Scripted::new("primary", vec![Reply::Research]));
    let r = router(&[(candidate("primary", Locality::Cloud, 1), &primary)]);
    let mut runner = ByokRunner::new(FakeSearch::default(), r);
    let saved = Saved::default();
    let mut d = driver(&saved);

    let outcome = runner
        .run(&mut d, "Como funciona X?", ResearchConfig::default(), at())
        .await
        .unwrap();
    assert!(matches!(outcome.status, Status::Done { .. }));
    assert_eq!(saved.0.lock().unwrap().len(), 1);
}
