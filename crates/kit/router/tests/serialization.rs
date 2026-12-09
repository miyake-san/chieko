//! Golden de serialização: os contratos públicos são estáveis byte a byte e o JSON não carrega
//! segredo algum (sem endpoint, sem chave, sem cabeçalho).

use std::collections::BTreeSet;

use kit_router::{
    AttemptRecord, CooldownState, ErrorClass, JudgeThresholds, JudgeVerdict, Locality,
    ModelCandidate, POLICY_VERSION, PrivacyClass, RouteContext, RoutePolicy, Rubric,
    RubricCriterion, TaskKind,
};

fn candidate(id: &str) -> ModelCandidate {
    ModelCandidate {
        id: id.to_owned(),
        provider: "local".to_owned(),
        model: id.to_owned(),
        locality: Locality::Local,
        priority: 1,
        context_window: 8_192,
        input_cost_per_1k_micros: 0,
        output_cost_per_1k_micros: 0,
        latency_p95_ms: 120,
        tasks: BTreeSet::from([TaskKind::Quick]),
        capabilities: BTreeSet::from(["json_schema_strict".to_owned()]),
        enabled: true,
    }
}

fn context() -> RouteContext {
    RouteContext {
        task: TaskKind::Quick,
        privacy: PrivacyClass::LocalOnly,
        estimated_input_tokens: 200,
        max_output_tokens: 400,
        budget_remaining_micros: Some(10_000),
        max_latency_ms: Some(2_000),
        required_capabilities: BTreeSet::from(["json_schema_strict".to_owned()]),
        candidates: vec![candidate("local-a")],
        cooldowns: Vec::new(),
        history: Vec::new(),
        now_ms: 1_000,
    }
}

#[test]
fn route_decision_json_is_pinned() {
    let decision = RoutePolicy::v1().decide(&context()).expect("decisão");
    let json = serde_json::to_string_pretty(&decision).expect("serializa");

    let expected = r#"{
  "policy_version": "kit-router/v1",
  "candidate": {
    "id": "local-a",
    "provider": "local",
    "model": "local-a",
    "locality": "local",
    "priority": 1,
    "context_window": 8192,
    "input_cost_per_1k_micros": 0,
    "output_cost_per_1k_micros": 0,
    "latency_p95_ms": 120,
    "tasks": [
      "quick"
    ],
    "capabilities": [
      "json_schema_strict"
    ],
    "enabled": true
  },
  "reason": "first_attempt",
  "estimated_cost_micros": 0,
  "estimated_latency_ms": 120,
  "trace": {
    "policy_version": "kit-router/v1",
    "candidates_seen": 1,
    "eligible": [
      "local-a"
    ],
    "rejected": []
  }
}"#;

    assert_eq!(json, expected);
    assert_eq!(decision.policy_version, POLICY_VERSION);
}

#[test]
fn serialized_decision_contains_no_secret_like_fields() {
    let decision = RoutePolicy::v1().decide(&context()).expect("decisão");
    let json = serde_json::to_string(&decision)
        .expect("serializa")
        .to_lowercase();
    for forbidden in [
        "api_key",
        "apikey",
        "authorization",
        "bearer",
        "secret",
        "password",
        "token",
    ] {
        assert!(
            !json.contains(forbidden),
            "campo suspeito no JSON: {forbidden}"
        );
    }
}

#[test]
fn cooldown_and_history_serialize_stably() {
    let cooldown = CooldownState {
        candidate_id: "local-a".to_owned(),
        consecutive_failures: 2,
        until_ms: 90_000,
    };
    let attempt = AttemptRecord {
        candidate_id: "local-a".to_owned(),
        error: ErrorClass::RateLimited,
        retry_after_ms: None,
    };
    assert_eq!(
        serde_json::to_string(&cooldown).expect("serializa"),
        r#"{"candidate_id":"local-a","consecutive_failures":2,"until_ms":90000}"#
    );
    assert_eq!(
        serde_json::to_string(&attempt).expect("serializa"),
        r#"{"candidate_id":"local-a","error":"rate_limited","retry_after_ms":null}"#
    );
}

fn rubric() -> Rubric {
    Rubric {
        version: "rubric/1".to_owned(),
        criteria: vec![RubricCriterion {
            id: "factuality".to_owned(),
            description: "sustentado pelas fontes".to_owned(),
            required: true,
            weight_milli: 1_000,
        }],
    }
}

#[test]
fn judge_verdict_json_is_pinned_and_gated_by_computed_overall() {
    let raw = r#"{
        "rubric_version": "rubric/1",
        "judge_model": "judge-local",
        "safety": "pass",
        "evidence": ["source:1"],
        "overall": 0.99,
        "scores": [
            {"criterion_id": "factuality", "score": 0.4, "rationale": "parcial"}
        ]
    }"#;
    let verdict = JudgeVerdict::parse_strict(raw, &rubric()).expect("válido");
    let outcome = verdict.evaluate(&rubric(), &JudgeThresholds::default());

    // O `overall` do judge (0.99) é ignorado; o calculado é 0.4 e reprova.
    assert!(!outcome.accepted);
    assert!((outcome.overall - 0.4).abs() < 1e-9);

    let json = serde_json::to_string(&verdict).expect("serializa");
    let round_trip: JudgeVerdict = serde_json::from_str(&json).expect("desserializa");
    assert_eq!(round_trip, verdict);
    assert_eq!(
        json,
        serde_json::to_string(&round_trip).expect("serializa de novo")
    );
}
