//! Testes de propriedade das invariantes da ADR-014 R4 ("nunca excede o orçamento", "local-only
//! nunca vai para cloud", "fallback sempre termina") e da serialização determinística.

use std::collections::BTreeSet;

use kit_router::{
    AttemptRecord, CooldownState, ErrorClass, FallbackPolicy, JudgeThresholds, JudgeVerdict,
    Locality, ModelCandidate, PrivacyClass, RouteContext, RouteDecision, RouteError, RoutePolicy,
    Rubric, RubricCriterion, SafetyLabel, TaskKind,
};
use proptest::prelude::*;

// ── estratégias ───────────────────────────────────────────────
fn locality() -> impl Strategy<Value = Locality> {
    prop_oneof![Just(Locality::Local), Just(Locality::Cloud)]
}

fn task_kind() -> impl Strategy<Value = TaskKind> {
    prop_oneof![
        Just(TaskKind::Quick),
        Just(TaskKind::Deep),
        Just(TaskKind::Code),
        Just(TaskKind::Extraction),
        Just(TaskKind::Judge),
        Just(TaskKind::Other),
    ]
}

fn candidate() -> impl Strategy<Value = ModelCandidate> {
    (
        "[a-z]{1,6}",
        locality(),
        0_u32..5,
        1_000_u32..200_000,
        0_u64..20_000,
        0_u64..20_000,
        0_u64..5_000,
        any::<bool>(),
    )
        .prop_map(
            |(
                id,
                locality,
                priority,
                context_window,
                input_cost,
                output_cost,
                latency,
                enabled,
            )| {
                ModelCandidate {
                    id,
                    provider: "p".to_owned(),
                    model: "m".to_owned(),
                    locality,
                    priority,
                    context_window,
                    input_cost_per_1k_micros: input_cost,
                    output_cost_per_1k_micros: output_cost,
                    latency_p95_ms: latency,
                    tasks: BTreeSet::new(),
                    capabilities: BTreeSet::new(),
                    enabled,
                }
            },
        )
}

fn context() -> impl Strategy<Value = RouteContext> {
    (
        task_kind(),
        prop_oneof![Just(PrivacyClass::Any), Just(PrivacyClass::LocalOnly)],
        0_u32..10_000,
        0_u32..4_000,
        prop::option::of(0_u64..50_000),
        prop::option::of(0_u64..10_000),
        prop::collection::vec(candidate(), 0..6),
        prop::collection::vec(cooldown_state(), 0..3),
        prop::collection::vec(attempt_record(), 0..4),
        any::<u64>(),
    )
        .prop_map(
            |(
                task,
                privacy,
                estimated_input_tokens,
                max_output_tokens,
                budget_remaining_micros,
                max_latency_ms,
                candidates,
                cooldowns,
                history,
                now_ms,
            )| RouteContext {
                task,
                privacy,
                estimated_input_tokens,
                max_output_tokens,
                budget_remaining_micros,
                max_latency_ms,
                required_capabilities: BTreeSet::new(),
                candidates,
                cooldowns,
                history,
                now_ms,
            },
        )
}

fn cooldown_state() -> impl Strategy<Value = CooldownState> {
    ("[a-z]{1,6}", 0_u32..4, any::<u64>()).prop_map(|(candidate_id, failures, until_ms)| {
        CooldownState {
            candidate_id,
            consecutive_failures: failures,
            until_ms,
        }
    })
}

fn error_class() -> impl Strategy<Value = ErrorClass> {
    prop_oneof![
        Just(ErrorClass::RateLimited),
        Just(ErrorClass::Timeout),
        Just(ErrorClass::Server),
        Just(ErrorClass::Transport),
        Just(ErrorClass::Auth),
        Just(ErrorClass::ContextTooLong),
        Just(ErrorClass::Contract),
        Just(ErrorClass::BadRequest),
        Just(ErrorClass::PolicyDenied),
        Just(ErrorClass::Unknown),
    ]
}

fn attempt_record() -> impl Strategy<Value = AttemptRecord> {
    ("[a-z]{1,6}", error_class(), prop::option::of(0_u64..60_000)).prop_map(
        |(candidate_id, error, retry_after_ms)| AttemptRecord {
            candidate_id,
            error,
            retry_after_ms,
        },
    )
}

// No I/O: o relógio aqui é o próprio contador de tentativas (puro).
fn context_with(candidates: Vec<ModelCandidate>, history: Vec<AttemptRecord>) -> RouteContext {
    RouteContext {
        task: TaskKind::Quick,
        privacy: PrivacyClass::Any,
        estimated_input_tokens: 500,
        max_output_tokens: 500,
        budget_remaining_micros: None,
        max_latency_ms: None,
        required_capabilities: BTreeSet::new(),
        candidates,
        cooldowns: Vec::new(),
        history,
        now_ms: 0,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// "Nunca excede o orçamento" — e o custo reportado é recomputável a partir do candidato.
    #[test]
    fn decision_never_exceeds_budget(ctx in context()) {
        let policy = RoutePolicy::v1();
        if let Ok(decision) = policy.decide(&ctx) {
            let recomputed = decision.candidate.estimated_cost_micros(
                ctx.estimated_input_tokens,
                ctx.max_output_tokens,
            );
            prop_assert_eq!(decision.estimated_cost_micros, recomputed);
            if let Some(budget) = ctx.budget_remaining_micros {
                prop_assert!(decision.estimated_cost_micros <= budget);
            }
            if let Some(max_latency) = ctx.max_latency_ms {
                prop_assert!(decision.candidate.latency_p95_ms <= max_latency);
            }
        }
    }

    /// "Local-only nunca vai para cloud", seja qual for a ordem/prioridade dos candidatos.
    #[test]
    fn local_only_never_selects_cloud(mut ctx in context()) {
        ctx.privacy = PrivacyClass::LocalOnly;
        if let Ok(decision) = RoutePolicy::v1().decide(&ctx) {
            prop_assert_eq!(decision.candidate.locality, Locality::Local);
        }
        // Se nenhum candidato local existe, a única saída aceitável é erro explícito.
        let only_cloud = ctx.candidates.iter().all(|candidate| candidate.locality == Locality::Cloud);
        if only_cloud && ctx.history.is_empty() {
            let rejected = RoutePolicy::v1()
                .decide(&ctx)
                .is_err_and(|error| matches!(error, RouteError::NoEligibleCandidate { .. }));
            prop_assert!(rejected);
        }
    }

    /// "Fallback sempre termina": o laço de tentativas é limitado pela política.
    #[test]
    fn fallback_always_terminates(ctx in context()) {
        let policy = RoutePolicy::v1();
        let limit = policy.fallback.effective_max_attempts();
        let mut history: Vec<AttemptRecord> = Vec::new();
        let mut attempts = 0_u32;

        let terminated = loop {
            let mut current = ctx.clone();
            current.history = history.clone();
            current.cooldowns.clear();
            match policy.decide(&current) {
                Ok(decision) => {
                    attempts += 1;
                    prop_assert!(attempts <= limit, "passou do limite de tentativas");
                    // Simula a falha mais leve: erro transitório no candidato escolhido.
                    history.push(AttemptRecord {
                        candidate_id: decision.candidate.id,
                        error: ErrorClass::Timeout,
                        retry_after_ms: None,
                    });
                }
                Err(error) => break error,
            }
        };

        prop_assert!(attempts <= limit);
        let terminal = matches!(
            terminated,
            RouteError::AttemptsExhausted { .. } | RouteError::NoEligibleCandidate { .. }
        );
        prop_assert!(terminal);
    }

    /// Serialização determinística: bytes estáveis, round-trip estável e trilha ordenada.
    #[test]
    fn decision_serializes_deterministically(ctx in context()) {
        let policy = RoutePolicy::v1();
        if let Ok(decision) = policy.decide(&ctx) {
            let first = serde_json::to_string(&decision).expect("serializa");
            let parsed: RouteDecision = serde_json::from_str(&first).expect("desserializa");
            let second = serde_json::to_string(&parsed).expect("serializa de novo");
            prop_assert_eq!(&first, &second);

            let trace = serde_json::to_value(&decision.trace).expect("serializa trilha");
            let trace_again = serde_json::to_value(&decision.trace).expect("serializa trilha");
            prop_assert_eq!(trace, trace_again);
            prop_assert_eq!(decision.trace.policy_version.as_str(), kit_router::POLICY_VERSION);
        }
    }

    /// A ordem de entrada dos candidatos não muda a decisão (ordenação total).
    #[test]
    fn decision_is_independent_of_candidate_order(
        ctx in context(),
        seed in any::<u64>(),
    ) {
        let mut shuffled = ctx.clone();
        let length = shuffled.candidates.len();
        let mut state = seed;
        // Fisher-Yates determinístico a partir de `seed`.
        for index in (1..length).rev() {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let swap_with = usize::try_from(state % (index as u64 + 1)).unwrap_or(0);
            shuffled.candidates.swap(index, swap_with);
        }

        let policy = RoutePolicy::v1();
        let left = policy.decide(&ctx).map(|d| d.candidate.id);
        let right = policy.decide(&shuffled).map(|d| d.candidate.id);
        prop_assert_eq!(left, right);
    }
}

fn rubric() -> Rubric {
    Rubric {
        version: "rubric/1".to_owned(),
        criteria: vec![
            RubricCriterion {
                id: "factuality".to_owned(),
                description: "sustentado pelas fontes".to_owned(),
                required: true,
                weight_milli: 500,
            },
            RubricCriterion {
                id: "clarity".to_owned(),
                description: "claro".to_owned(),
                required: false,
                weight_milli: 500,
            },
        ],
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Judge: qualquer JSON truncado/adulterado gera erro explícito, nunca um score.
    #[test]
    fn corrupted_judge_json_is_never_a_score(
        factuality in -1.0_f64..2.0,
        clarity in -1.0_f64..2.0,
        safety_pass in any::<bool>(),
        truncate in 0_usize..12,
    ) {
        let raw = serde_json::json!({
            "rubric_version": "rubric/1",
            "judge_model": "judge-property",
            "safety": if safety_pass { "pass" } else { "fail" },
            "evidence": ["source:1"],
            "scores": [
                {"criterion_id": "factuality", "score": factuality, "rationale": "r"},
                {"criterion_id": "clarity", "score": clarity, "rationale": "r"}
            ]
        })
        .to_string();

        let truncated: String = raw.chars().take(truncate).collect();
        if truncated != raw {
            prop_assert!(matches!(
                JudgeVerdict::parse_strict(&truncated, &rubric()),
                Err(kit_router::JudgeError::InvalidJson(_))
            ));
        }

        let parsed = JudgeVerdict::parse_strict(&raw, &rubric());
        let in_range = (-0.0..=1.0).contains(&factuality) && (-0.0..=1.0).contains(&clarity);
        if in_range {
            let verdict = parsed.expect("veredito válido");
            let outcome = verdict.evaluate(&rubric(), &JudgeThresholds::default());
            prop_assert!(outcome.overall.is_finite());
            prop_assert!((0.0..=1.0).contains(&outcome.overall));
            if verdict.safety == SafetyLabel::Fail {
                prop_assert!(!outcome.accepted);
            }
        } else {
            let out_of_range = matches!(parsed, Err(kit_router::JudgeError::ScoreOutOfRange { .. }));
            prop_assert!(out_of_range);
        }
    }
}

#[test]
fn default_fallback_policy_has_bounded_attempts() {
    let policy = FallbackPolicy::default();
    assert!(policy.effective_max_attempts() <= kit_router::HARD_MAX_ATTEMPTS);
    let unbounded = FallbackPolicy {
        max_attempts: u32::MAX,
        ..FallbackPolicy::default()
    };
    assert_eq!(
        unbounded.effective_max_attempts(),
        kit_router::HARD_MAX_ATTEMPTS
    );
    let decision = RoutePolicy {
        fallback: unbounded,
        ..RoutePolicy::v1()
    }
    .decide(&context_with(Vec::new(), Vec::new()));
    assert!(decision.is_err());
}
