//! `kit-router` — roteamento de LLM puro e determinístico + avaliação híbrida (ADR-014).
//!
//! Zero I/O: nada aqui abre socket, lê ambiente ou consulta relógio. O chamador fornece
//! candidatos, orçamento, cooldowns, histórico e `now_ms`; o crate devolve uma decisão auditável
//! ([`RouteDecision`] + [`RouteTrace`]) ou um erro explícito ([`RouteError`]).
//!
//! Três invariantes são testados por propriedade (ver `tests/properties.rs`):
//!
//! * **orçamento**: a decisão nunca custa mais que `budget_remaining_micros`;
//! * **privacidade**: `PrivacyClass::LocalOnly` nunca escolhe candidato `Locality::Cloud`;
//! * **terminação**: o laço de fallback termina em no máximo `effective_max_attempts()` passos.
//!
//! Avaliação: [`run_programmatic_checks`] cobre citações/tamanho de forma determinística, e
//! [`JudgeVerdict::parse_strict`] recusa JSON inválido com erro explícito (nunca nota silenciosa).
//!
//! ```no_run
//! use kit_router::{RouteContext, RouteDecision, RoutePolicy};
//!
//! # fn run(context: &RouteContext) -> Result<RouteDecision, kit_router::RouteError> {
//! RoutePolicy::v1().decide(context)
//! # }
//! ```
#![deny(missing_docs)]

pub mod cooldown;
pub mod eval;
pub mod fallback;
pub mod model;
pub mod policy;

pub use cooldown::CooldownState;
pub use eval::{
    CheckResult, CriterionScore, EvaluationOutcome, JudgeError, JudgeThresholds, JudgeVerdict,
    ProgrammaticReport, Rubric, RubricCriterion, SafetyLabel, check_citations, check_json,
    check_size, check_urls, citation_numbers, run_programmatic_checks,
};
pub use fallback::{AttemptRecord, BackoffSpec, ErrorClass, FallbackPolicy, HARD_MAX_ATTEMPTS};
pub use model::{Locality, ModelCandidate, PrivacyClass, RouteContext, TaskKind};
pub use policy::{
    POLICY_VERSION, RejectReason, RejectedCandidate, RouteDecision, RouteError, RoutePolicy,
    RouteReason, RouteTrace,
};
