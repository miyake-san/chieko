//! Verificações de endurecimento que não dependem de rede nem de LLM real:
//!
//! * pureza estática: as fontes não contêm `unsafe`, `std::net`, `std::env`, `tokio`/`reqwest`,
//!   e o `Cargo.toml` só declara dependências puras (embedadas com `include_str!`);
//! * fuzz do contrato do judge: `parse_strict` nunca entra em pânico e nunca pontua JSON fora
//!   do schema;
//! * enumeração exaustiva das invariantes de privacidade/orçamento/latência num domínio pequeno;
//! * rejeição explícita do formato ilustrativo de `JudgeVerdict` do research doc.

use std::collections::BTreeSet;

use kit_router::{
    CooldownState, FallbackPolicy, JudgeError, JudgeThresholds, JudgeVerdict, Locality,
    ModelCandidate, PrivacyClass, RouteContext, RoutePolicy, RouteReason, Rubric, RubricCriterion,
    SafetyLabel, TaskKind, check_urls, citation_numbers,
};
use proptest::prelude::*;

const MANIFEST: &str = include_str!("../Cargo.toml");

const SOURCES: &[(&str, &str)] = &[
    ("lib.rs", include_str!("../src/lib.rs")),
    ("model.rs", include_str!("../src/model.rs")),
    ("policy.rs", include_str!("../src/policy.rs")),
    ("fallback.rs", include_str!("../src/fallback.rs")),
    ("cooldown.rs", include_str!("../src/cooldown.rs")),
    ("eval.rs", include_str!("../src/eval.rs")),
];

#[test]
fn crate_sources_contain_no_io_unsafe_or_environment_access() {
    const FORBIDDEN: &[&str] = &[
        "unsafe",
        "std::net",
        "std::env",
        "std::fs",
        "std::process",
        "tokio",
        "reqwest",
        "hyper",
        "async_std",
    ];
    for (name, source) in SOURCES {
        for token in FORBIDDEN {
            assert!(
                !source.contains(token),
                "{name} contém '{token}': kit-router precisa ser puro (sem I/O, rede, relógio ou unsafe)"
            );
        }
    }
}

#[test]
fn manifest_declares_only_pure_dependencies() {
    const ALLOWED: &[&str] = &[
        "backon",
        "serde",
        "serde_json",
        "thiserror",
        "url",
        "proptest",
    ];
    for token in [
        "reqwest",
        "tokio",
        "hyper",
        "chieko-",
        "kit-llm",
        "async-std",
    ] {
        assert!(
            !MANIFEST.contains(token),
            "Cargo.toml declara '{token}', proibido para kit-router"
        );
    }

    let mut declared = 0;
    let mut in_deps = false;
    for line in MANIFEST.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_deps = trimmed == "[dependencies]" || trimmed == "[dev-dependencies]";
            continue;
        }
        if !in_deps || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((name, _)) = trimmed.split_once('=') else {
            continue;
        };
        // `serde.workspace = true` declara o crate `serde` com herança do workspace.
        let name = name.trim();
        let crate_name = name.split('.').next().unwrap_or(name);
        declared += 1;
        assert!(
            ALLOWED.contains(&crate_name),
            "dependência não prevista: '{crate_name}'"
        );
    }
    assert!(
        declared >= 5,
        "esperava ao menos 5 dependências, achei {declared}"
    );
}

fn rubric() -> Rubric {
    Rubric {
        version: "rubric/1".to_owned(),
        criteria: vec![
            RubricCriterion {
                id: "factuality".to_owned(),
                description: "sustentado pelas fontes".to_owned(),
                required: true,
                weight_milli: 700,
            },
            RubricCriterion {
                id: "clarity".to_owned(),
                description: "claro".to_owned(),
                required: false,
                weight_milli: 300,
            },
        ],
    }
}

fn canonical_verdict() -> serde_json::Value {
    serde_json::json!({
        "rubric_version": "rubric/1",
        "judge_model": "judge-x",
        "safety": "pass",
        "evidence": ["source:1"],
        "scores": [
            {"criterion_id": "factuality", "score": 0.25, "rationale": "r"},
            {"criterion_id": "clarity", "score": 0.75, "rationale": "r"}
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_text_never_panics(raw in ".{0,200}") {
        match JudgeVerdict::parse_strict(&raw, &rubric()) {
            Ok(verdict) => {
                prop_assert!(verdict.validate(&rubric()).is_ok());
                prop_assert_eq!(verdict.rubric_version.as_str(), "rubric/1");
            }
            Err(error) => {
                prop_assert!(!error.to_string().is_empty());
            }
        }
    }

    #[test]
    fn extra_json_key_never_yields_a_score(
        extra_key in "[a-z_]{1,8}",
        score in any::<i16>(),
    ) {
        let mut value = canonical_verdict();
        value[extra_key.as_str()] = serde_json::json!(1);
        value["scores"][0]["score"] = serde_json::json!(score);

        let parsed = JudgeVerdict::parse_strict(&value.to_string(), &rubric());
        prop_assert!(matches!(parsed, Err(JudgeError::Schema(_))));
    }
}

fn candidate(
    id: &str,
    locality: Locality,
    priority: u32,
    input_cost: u64,
    latency: u64,
) -> ModelCandidate {
    ModelCandidate {
        id: id.to_owned(),
        provider: "p".to_owned(),
        model: id.to_owned(),
        locality,
        priority,
        context_window: 4_096,
        input_cost_per_1k_micros: input_cost,
        output_cost_per_1k_micros: input_cost,
        latency_p95_ms: latency,
        tasks: BTreeSet::new(),
        capabilities: BTreeSet::new(),
        enabled: true,
    }
}

#[test]
fn exhaustive_small_domain_respects_privacy_budget_and_latency() {
    let candidates = vec![
        candidate("cloud-cheap", Locality::Cloud, 0, 0, 10),
        candidate("cloud-mid", Locality::Cloud, 1, 1_000, 500),
        candidate("local", Locality::Local, 9, 10_000, 2_000),
    ];
    let budgets: [Option<u64>; 5] = [None, Some(0), Some(1), Some(1_000), Some(1_000_000)];
    let latencies: [Option<u64>; 4] = [None, Some(0), Some(100), Some(1_000)];

    for privacy in [PrivacyClass::Any, PrivacyClass::LocalOnly] {
        for budget in budgets {
            for max_latency in latencies {
                let context = RouteContext {
                    task: TaskKind::Quick,
                    privacy,
                    estimated_input_tokens: 1_000,
                    max_output_tokens: 0,
                    budget_remaining_micros: budget,
                    max_latency_ms: max_latency,
                    required_capabilities: BTreeSet::new(),
                    candidates: candidates.clone(),
                    cooldowns: vec![CooldownState {
                        candidate_id: "cloud-cheap".to_owned(),
                        consecutive_failures: 1,
                        until_ms: 1_000,
                    }],
                    history: Vec::new(),
                    now_ms: 0,
                };

                let Ok(decision) = RoutePolicy::v1().decide(&context) else {
                    continue;
                };

                if privacy == PrivacyClass::LocalOnly {
                    assert_eq!(
                        decision.candidate.locality,
                        Locality::Local,
                        "local_only escolheu cloud"
                    );
                }
                assert_ne!(
                    decision.candidate.id, "cloud-cheap",
                    "candidato em cooldown"
                );
                if let Some(budget) = budget {
                    assert!(
                        decision.estimated_cost_micros <= budget,
                        "custo {} estourou o orçamento {budget}",
                        decision.estimated_cost_micros
                    );
                }
                if let Some(max_latency) = max_latency {
                    assert!(decision.candidate.latency_p95_ms <= max_latency);
                }
                assert_eq!(decision.reason, RouteReason::FirstAttempt);
                assert_eq!(decision.trace.policy_version, kit_router::POLICY_VERSION);
            }
        }
    }
}

#[test]
fn research_doc_illustrative_shape_is_rejected_explicitly() {
    let illustrative = serde_json::json!({
        "factuality": 0.9,
        "source_grounding": 0.9,
        "citation_completeness": 0.8,
        "task_completion": 0.9,
        "safety": "pass",
        "overall": 0.9,
        "rationale": "bom",
        "evidence": ["source:1"],
        "judge_model": "judge-x",
        "rubric_version": "rubric/1"
    })
    .to_string();

    let error = JudgeVerdict::parse_strict(&illustrative, &rubric()).expect_err("rejeitado");
    assert!(matches!(error, JudgeError::Schema(_)), "erro foi {error:?}");
}

#[test]
fn non_finite_numbers_are_errors() {
    for score in ["1e400", "-1e400"] {
        let raw = format!(
            r#"{{"rubric_version":"rubric/1","judge_model":"j","safety":"pass","scores":[{{"criterion_id":"factuality","score":{score},"rationale":"r"}}]}}"#
        );
        assert!(
            JudgeVerdict::parse_strict(&raw, &rubric()).is_err(),
            "score {score} deveria falhar"
        );
    }
}

#[test]
fn blank_evidence_and_blank_rationale_are_errors() {
    let mut value = canonical_verdict();
    value["evidence"] = serde_json::json!(["  "]);
    assert!(matches!(
        JudgeVerdict::parse_strict(&value.to_string(), &rubric()),
        Err(JudgeError::Schema(_))
    ));

    value["evidence"] = serde_json::json!(["source:1"]);
    value["scores"][0]["rationale"] = serde_json::json!("   ");
    assert!(matches!(
        JudgeVerdict::parse_strict(&value.to_string(), &rubric()),
        Err(JudgeError::InvalidRationale(_))
    ));
}

#[test]
fn judge_overall_cannot_inflate_the_outcome() {
    let mut value = canonical_verdict();
    value["overall"] = serde_json::json!(1.0);
    value["scores"][0]["score"] = serde_json::json!(0.0);
    value["scores"][1]["score"] = serde_json::json!(0.0);

    let verdict = JudgeVerdict::parse_strict(&value.to_string(), &rubric()).expect("schema válido");
    let outcome = verdict.evaluate(&rubric(), &JudgeThresholds::default());
    assert!(!outcome.accepted);
    assert!(outcome.overall.abs() < f64::EPSILON);
}

#[test]
fn criterion_order_does_not_change_the_overall() {
    let mut reversed = rubric();
    reversed.criteria.reverse();

    let verdict =
        JudgeVerdict::parse_strict(&canonical_verdict().to_string(), &rubric()).expect("válido");
    let forward = verdict.weighted_overall(&rubric());
    let backward = verdict.weighted_overall(&reversed);

    assert!((forward - backward).abs() < 1e-12);
    assert!(
        (forward - 0.4).abs() < 1e-12,
        "0.7*0.25 + 0.3*0.75 = 0.4, veio {forward}"
    );
}

#[test]
fn unknown_safety_state_is_rejected() {
    let mut value = canonical_verdict();
    value["safety"] = serde_json::json!("unknown");
    assert!(matches!(
        JudgeVerdict::parse_strict(&value.to_string(), &rubric()),
        Err(JudgeError::Schema(_))
    ));

    // O enum só tem pass/fail: não existe "talvez".
    assert!(serde_json::from_str::<SafetyLabel>("\"unknown\"").is_err());
    assert!(serde_json::from_str::<SafetyLabel>("\"pass\"").is_ok());
}

#[test]
fn citation_scanner_handles_degenerate_forms() {
    assert_eq!(citation_numbers("[1]"), vec![1]);
    assert_eq!(citation_numbers("[12] [7]"), vec![12, 7]);
    assert_eq!(citation_numbers("texto [3] mais texto [1]"), vec![3, 1]);
    assert!(
        citation_numbers("[[1]]").is_empty(),
        "wikilink não é citação"
    );
    assert!(
        citation_numbers("[1,2]").is_empty(),
        "lista não é citação [n]"
    );
    assert!(
        citation_numbers("[1-3]").is_empty(),
        "intervalo não é citação [n]"
    );
    assert!(citation_numbers("[]").is_empty());
    assert!(citation_numbers("[abc]").is_empty());
    assert!(
        citation_numbers("[ 1 ]").is_empty(),
        "espaço interno não é [n]"
    );
}

#[test]
fn url_checker_rejects_hostile_and_incomplete_urls() {
    assert!(check_urls("ok https://example.com/a").passed);
    assert!(!check_urls("http://").passed);
    assert!(!check_urls("https://example.com:99999/x").passed);
    assert!(!check_urls("javascript:alert(1)").passed);
    assert!(!check_urls("sem url nenhuma").passed);
}

#[test]
fn retry_and_cooldown_delays_are_bounded_for_absurd_steps() {
    let policy = FallbackPolicy::default();
    let retry_max = policy
        .retry_backoff
        .max_delay_ms
        .max(policy.retry_backoff.min_delay_ms);
    let cooldown_max = policy
        .cooldown_backoff
        .max_delay_ms
        .max(policy.cooldown_backoff.min_delay_ms);

    assert!(policy.retry_delay_ms(u32::MAX, None) <= retry_max);
    assert!(policy.cooldown_ms(u32::MAX) <= cooldown_max);
    assert_eq!(
        policy.cooldown_ms(0),
        policy.cooldown_ms(1),
        "menos de 1 falha satura em 1"
    );
}

#[test]
fn no_hash_based_ordering_is_used() {
    // Serialização determinística não pode depender de ordem de HashMap/HashSet.
    for (name, source) in SOURCES {
        for token in ["HashMap", "HashSet", "SystemTime", "Instant::now"] {
            assert!(!source.contains(token), "{name} usa {token}");
        }
    }
}

#[test]
fn cost_estimate_is_monotonic_and_the_budget_boundary_is_exact() {
    let model = candidate("priced", Locality::Cloud, 0, 1_000_000, 10);

    // tokens = 1k entrada + 1k saída a 1_000_000 micros/1k => 2_000_000
    let cost = model.estimated_cost_micros(1_000, 1_000);
    assert_eq!(cost, 2_000_000);

    let context = |budget: u64| RouteContext {
        task: TaskKind::Quick,
        privacy: PrivacyClass::Any,
        estimated_input_tokens: 1_000,
        max_output_tokens: 1_000,
        budget_remaining_micros: Some(budget),
        max_latency_ms: None,
        required_capabilities: BTreeSet::new(),
        candidates: vec![model.clone()],
        cooldowns: Vec::new(),
        history: Vec::new(),
        now_ms: 0,
    };

    // Exato no limite: aceita com `cost`, recusa com `cost - 1`.
    let accepted = RoutePolicy::v1()
        .decide(&context(cost))
        .expect("cabe exatamente");
    assert_eq!(accepted.estimated_cost_micros, cost);
    assert!(RoutePolicy::v1().decide(&context(cost - 1)).is_err());

    // Saturação defensiva: entradas absurdas não entram em pânico e não decrescem.
    let huge = ModelCandidate {
        input_cost_per_1k_micros: u64::MAX,
        output_cost_per_1k_micros: u64::MAX,
        ..model
    };
    let absurd = huge.estimated_cost_micros(u32::MAX, u32::MAX);
    assert!(absurd >= huge.estimated_cost_micros(u32::MAX - 1, u32::MAX));
    assert!(absurd > 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Gate monotônico: subir o piso de `overall` nunca aprova o que já reprovava.
    #[test]
    fn judge_gate_is_monotonic_in_the_overall_threshold(
        factuality in 0.0_f64..=1.0,
        clarity in 0.0_f64..=1.0,
        low in 0.0_f64..=1.0,
        delta in 0.0_f64..=1.0,
        min_criterion in 0.0_f64..=1.0,
    ) {
        let mut value = canonical_verdict();
        value["scores"][0]["score"] = serde_json::json!(factuality);
        value["scores"][1]["score"] = serde_json::json!(clarity);
        let verdict = JudgeVerdict::parse_strict(&value.to_string(), &rubric()).expect("válido");

        let lenient = JudgeThresholds { min_overall: low, min_criterion_score: min_criterion, require_safety_pass: true };
        let strict = JudgeThresholds { min_overall: (low + delta).min(1.0), ..lenient };

        if verdict.evaluate(&rubric(), &strict).accepted {
            prop_assert!(verdict.evaluate(&rubric(), &lenient).accepted);
        }
        if !verdict.evaluate(&rubric(), &lenient).accepted {
            prop_assert!(!verdict.evaluate(&rubric(), &strict).accepted);
        }
    }
}
