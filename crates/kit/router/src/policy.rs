//! `RoutePolicy` v1: função pura e determinística sobre [`RouteContext`].
//!
//! Regras, em ordem (ADR-014 R4):
//!
//! 1. falha não recuperável na história → requisição **abortada** (sem trocar de modelo);
//! 2. tentativas esgotadas → erro terminal (fallback é limitado por construção);
//! 3. filtragem rígida: `enabled`, tarefa, capabilities, **privacidade** (`LocalOnly` nunca
//!    considera candidato `Cloud`), contexto suficiente, cooldown vigente, teto de custo e de
//!    latência;
//! 4. ordenação total e estável: `(priority, custo estimado, latência, id)` — o `id` fecha o
//!    empate, então permutar a entrada não muda a decisão;
//! 5. a primeira posição é a escolha; o motivo da escolha vai no `RouteDecision`.
//!
//! Nada aqui lê relógio, ambiente ou rede: `now_ms`, custos e candidatos vêm do contexto, e o
//! resultado é serializável para auditoria (`RouteTrace`) **sem** endpoint, cabeçalho ou chave.

use serde::{Deserialize, Serialize};

use crate::cooldown::{self, CooldownState};
use crate::fallback::{AttemptRecord, ErrorClass, FallbackPolicy};
use crate::model::{Locality, ModelCandidate, PrivacyClass, RouteContext};

/// Versão da política. Muda quando a semântica de decisão muda; vai em toda decisão/registro.
pub const POLICY_VERSION: &str = "kit-router/v1";

/// Por que este candidato foi descartado (auditoria; sem dados sensíveis).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    /// `enabled = false`.
    Disabled,
    /// A tarefa não está na lista do candidato.
    TaskNotSupported,
    /// Falta alguma capability exigida.
    MissingCapability,
    /// `local_only` e o candidato é cloud (regra rígida).
    PrivacyForbidden,
    /// Janela de contexto menor que entrada + saída.
    ContextTooSmall,
    /// Em cooldown no instante da decisão.
    CoolingDown,
    /// Custo estimado acima do orçamento restante.
    OverBudget,
    /// Latência estimada acima do teto.
    OverLatency,
    /// Já falhou nesta requisição e não pode/repetição acabou.
    RetriesExhausted,
}

/// Candidato descartado, com o motivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedCandidate {
    /// Id do candidato.
    pub candidate_id: String,
    /// Motivo.
    pub reason: RejectReason,
}

/// Trilha auditável da decisão: o que entrou, o que sobrou e por quê.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteTrace {
    /// Versão da política que decidiu.
    pub policy_version: String,
    /// Quantos candidatos vieram no contexto.
    pub candidates_seen: usize,
    /// Ids elegíveis, já na ordem de preferência (determinística).
    pub eligible: Vec<String>,
    /// Descartados com motivo, ordenados por `(candidate_id, reason)` — a trilha não depende da
    /// ordem em que os candidatos chegaram.
    pub rejected: Vec<RejectedCandidate>,
}

impl RouteTrace {
    fn new(policy_version: &str, candidates_seen: usize) -> Self {
        Self {
            policy_version: policy_version.to_owned(),
            candidates_seen,
            eligible: Vec::new(),
            rejected: Vec::new(),
        }
    }
}

/// Motivo da escolha (curto, estável, serializável).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteReason {
    /// Primeira tentativa da requisição.
    FirstAttempt,
    /// Repetição no mesmo candidato após falha transitória.
    RetrySameCandidate,
    /// Troca para o próximo candidato elegível.
    Failover,
}

/// Decisão: candidato escolhido + estimativas + trilha.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteDecision {
    /// Versão da política.
    pub policy_version: String,
    /// Candidato escolhido.
    pub candidate: ModelCandidate,
    /// Por que ele foi escolhido.
    pub reason: RouteReason,
    /// Custo máximo estimado da chamada (micro-unidades).
    pub estimated_cost_micros: u64,
    /// Latência p95 estimada do candidato.
    pub estimated_latency_ms: u64,
    /// Trilha auditável.
    pub trace: RouteTrace,
}

/// Erro de roteamento. Sempre terminal e explícito — nunca "escolhe qualquer um".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    /// Nenhum candidato passou nos filtros rígidos.
    #[error("nenhum candidato elegível ({} vistos, {} descartados)", .trace.candidates_seen, .trace.rejected.len())]
    NoEligibleCandidate {
        /// Trilha com os motivos.
        trace: RouteTrace,
    },
    /// O limite de tentativas da requisição foi atingido.
    #[error("tentativas esgotadas (limite da política)")]
    AttemptsExhausted {
        /// Trilha do estado final.
        trace: RouteTrace,
    },
    /// A última falha não é recuperável: trocar de modelo não ajuda.
    #[error("falha não recuperável ({class:?}); requisição encerrada")]
    Aborted {
        /// Classe da falha.
        class: ErrorClass,
        /// Trilha do estado final.
        trace: RouteTrace,
    },
}

impl RouteError {
    /// Trilha correspondente (para gravar mesmo em falha).
    pub fn trace(&self) -> &RouteTrace {
        match self {
            Self::NoEligibleCandidate { trace }
            | Self::AttemptsExhausted { trace }
            | Self::Aborted { trace, .. } => trace,
        }
    }

    /// `true` se ainda faria sentido tentar outro candidato.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::NoEligibleCandidate { .. })
    }
}

/// Política de roteamento (v1: regras por prioridade).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutePolicy {
    /// Versão (default: [`POLICY_VERSION`]).
    pub version: String,
    /// Retry/fallback/cooldown.
    pub fallback: FallbackPolicy,
}

impl Default for RoutePolicy {
    fn default() -> Self {
        Self::v1()
    }
}

impl RoutePolicy {
    /// Política v1 com os padrões do crate.
    pub fn v1() -> Self {
        Self {
            version: POLICY_VERSION.to_owned(),
            fallback: FallbackPolicy::default(),
        }
    }

    /// Decide qual candidato usar. Função pura: mesma entrada ⇒ mesma saída.
    pub fn decide(&self, context: &RouteContext) -> Result<RouteDecision, RouteError> {
        let mut trace = RouteTrace::new(&self.version, context.candidates.len());
        let attempts = u32::try_from(context.history.len()).unwrap_or(u32::MAX);

        if attempts >= self.fallback.effective_max_attempts() {
            return Err(RouteError::AttemptsExhausted { trace });
        }
        if let Some(last) = context.history.last()
            && self.fallback.is_abort(last.error)
        {
            return Err(RouteError::Aborted {
                class: last.error,
                trace,
            });
        }

        let mut eligible: Vec<(ModelCandidate, u64)> = Vec::with_capacity(context.candidates.len());
        for candidate in &context.candidates {
            match self.reject_reason(context, candidate) {
                Some(reason) => trace.rejected.push(RejectedCandidate {
                    candidate_id: candidate.id.clone(),
                    reason,
                }),
                None => eligible.push((
                    candidate.clone(),
                    candidate.estimated_cost_micros(
                        context.estimated_input_tokens,
                        context.max_output_tokens,
                    ),
                )),
            }
        }

        eligible.sort_by(|(left, left_cost), (right, right_cost)| {
            left.priority
                .cmp(&right.priority)
                .then_with(|| left_cost.cmp(right_cost))
                .then_with(|| left.latency_p95_ms.cmp(&right.latency_p95_ms))
                .then_with(|| left.id.cmp(&right.id))
        });
        trace.rejected.sort_by(|left, right| {
            left.candidate_id
                .cmp(&right.candidate_id)
                .then_with(|| left.reason.cmp(&right.reason))
        });
        trace.eligible = eligible
            .iter()
            .map(|(candidate, _)| candidate.id.clone())
            .collect();

        let Some((candidate, cost)) = eligible.into_iter().next() else {
            return Err(RouteError::NoEligibleCandidate { trace });
        };

        let reason = match context.history.last() {
            None => RouteReason::FirstAttempt,
            Some(last) if last.candidate_id == candidate.id => RouteReason::RetrySameCandidate,
            Some(_) => RouteReason::Failover,
        };

        Ok(RouteDecision {
            policy_version: self.version.clone(),
            estimated_latency_ms: candidate.latency_p95_ms,
            estimated_cost_micros: cost,
            candidate,
            reason,
            trace,
        })
    }

    fn reject_reason(
        &self,
        context: &RouteContext,
        candidate: &ModelCandidate,
    ) -> Option<RejectReason> {
        if !candidate.enabled {
            return Some(RejectReason::Disabled);
        }
        if !candidate.tasks.is_empty() && !candidate.tasks.contains(&context.task) {
            return Some(RejectReason::TaskNotSupported);
        }
        if !context
            .required_capabilities
            .is_subset(&candidate.capabilities)
        {
            return Some(RejectReason::MissingCapability);
        }
        // Regra rígida de privacidade: nada de cloud em `local_only`, sem exceção de configuração.
        if context.privacy == PrivacyClass::LocalOnly && candidate.locality != Locality::Local {
            return Some(RejectReason::PrivacyForbidden);
        }
        let needed = u64::from(context.estimated_input_tokens)
            .saturating_add(u64::from(context.max_output_tokens));
        if needed > u64::from(candidate.context_window) {
            return Some(RejectReason::ContextTooSmall);
        }
        if cooldown::find(&context.cooldowns, &candidate.id)
            .is_some_and(|state| state.is_active(context.now_ms))
        {
            return Some(RejectReason::CoolingDown);
        }

        let cost = candidate
            .estimated_cost_micros(context.estimated_input_tokens, context.max_output_tokens);
        if context
            .budget_remaining_micros
            .is_some_and(|budget| cost > budget)
        {
            return Some(RejectReason::OverBudget);
        }
        if context
            .max_latency_ms
            .is_some_and(|max| candidate.latency_p95_ms > max)
        {
            return Some(RejectReason::OverLatency);
        }

        let previous: Vec<&AttemptRecord> = context
            .history
            .iter()
            .filter(|attempt| attempt.candidate_id == candidate.id)
            .collect();
        if previous.is_empty() {
            return None;
        }
        let failures = u32::try_from(previous.len()).unwrap_or(u32::MAX);
        let all_transient = previous.iter().all(|attempt| attempt.error.is_retryable());
        if !all_transient || failures > self.fallback.max_retries_per_candidate {
            return Some(RejectReason::RetriesExhausted);
        }
        None
    }

    /// Registra a falha de um candidato e devolve a espera antes da próxima tentativa.
    ///
    /// Puro: o chamador decide quando dormir. `Retry-After` vence o backoff quando é maior.
    pub fn register_failure(
        &self,
        cooldowns: &mut Vec<CooldownState>,
        attempt: &AttemptRecord,
        now_ms: u64,
    ) -> u64 {
        if !attempt.error.marks_unhealthy() {
            return self.fallback.retry_delay_ms(0, attempt.retry_after_ms);
        }

        let failures = cooldown::find(cooldowns, &attempt.candidate_id)
            .map(|state| state.consecutive_failures.saturating_add(1))
            .unwrap_or(1);
        let until_ms = now_ms.saturating_add(self.fallback.cooldown_ms(failures));
        cooldown::upsert(
            cooldowns,
            CooldownState {
                candidate_id: attempt.candidate_id.clone(),
                consecutive_failures: failures,
                until_ms,
            },
        );

        self.fallback
            .retry_delay_ms(failures.saturating_sub(1), attempt.retry_after_ms)
    }

    /// Marca sucesso: remove o cooldown do candidato.
    pub fn register_success(&self, cooldowns: &mut Vec<CooldownState>, candidate_id: &str) {
        cooldown::record_success(cooldowns, candidate_id);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::model::{Locality, TaskKind};

    fn candidate(id: &str, locality: Locality, priority: u32) -> ModelCandidate {
        ModelCandidate {
            id: id.to_owned(),
            provider: "p".to_owned(),
            model: id.to_owned(),
            locality,
            priority,
            context_window: 128_000,
            input_cost_per_1k_micros: 1_000,
            output_cost_per_1k_micros: 4_000,
            latency_p95_ms: 1_000,
            tasks: BTreeSet::new(),
            capabilities: BTreeSet::new(),
            enabled: true,
        }
    }

    fn context(candidates: Vec<ModelCandidate>) -> RouteContext {
        RouteContext {
            task: TaskKind::Quick,
            privacy: PrivacyClass::Any,
            estimated_input_tokens: 1_000,
            max_output_tokens: 500,
            budget_remaining_micros: None,
            max_latency_ms: None,
            required_capabilities: BTreeSet::new(),
            candidates,
            cooldowns: Vec::new(),
            history: Vec::new(),
            now_ms: 0,
        }
    }

    #[test]
    fn picks_lowest_priority_then_cheapest() {
        let mut expensive = candidate("b", Locality::Cloud, 1);
        expensive.input_cost_per_1k_micros = 9_000;
        let mut cheap = candidate("a", Locality::Cloud, 1);
        cheap.input_cost_per_1k_micros = 100;
        let decision = RoutePolicy::v1()
            .decide(&context(vec![expensive, cheap]))
            .expect("há candidato elegível");
        assert_eq!(decision.candidate.id, "a");
        assert_eq!(decision.reason, RouteReason::FirstAttempt);
        assert_eq!(decision.policy_version, POLICY_VERSION);
    }

    #[test]
    fn local_only_never_picks_cloud() {
        let mut ctx = context(vec![
            candidate("cloud", Locality::Cloud, 1),
            candidate("local", Locality::Local, 50),
        ]);
        ctx.privacy = PrivacyClass::LocalOnly;
        let decision = RoutePolicy::v1().decide(&ctx).expect("local existe");
        assert_eq!(decision.candidate.id, "local");
        assert_eq!(
            decision.trace.rejected[0].reason,
            RejectReason::PrivacyForbidden
        );
    }

    #[test]
    fn local_only_without_local_candidate_fails_explicitly() {
        let mut ctx = context(vec![candidate("cloud", Locality::Cloud, 1)]);
        ctx.privacy = PrivacyClass::LocalOnly;
        let error = RoutePolicy::v1().decide(&ctx).expect_err("sem local");
        assert!(matches!(error, RouteError::NoEligibleCandidate { .. }));
    }

    #[test]
    fn budget_cap_is_hard() {
        let mut ctx = context(vec![candidate("a", Locality::Cloud, 1)]);
        ctx.budget_remaining_micros = Some(1);
        let error = RoutePolicy::v1().decide(&ctx).expect_err("acima do teto");
        assert_eq!(error.trace().rejected[0].reason, RejectReason::OverBudget);
    }

    #[test]
    fn cooldown_removes_candidate() {
        let mut ctx = context(vec![candidate("a", Locality::Cloud, 1)]);
        ctx.now_ms = 1_000;
        ctx.cooldowns.push(CooldownState {
            candidate_id: "a".to_owned(),
            consecutive_failures: 1,
            until_ms: 2_000,
        });
        let error = RoutePolicy::v1().decide(&ctx).expect_err("em cooldown");
        assert_eq!(error.trace().rejected[0].reason, RejectReason::CoolingDown);
    }

    #[test]
    fn non_retryable_error_aborts() {
        let mut ctx = context(vec![candidate("a", Locality::Cloud, 1)]);
        ctx.history.push(AttemptRecord {
            candidate_id: "a".to_owned(),
            error: ErrorClass::BadRequest,
            retry_after_ms: None,
        });
        let error = RoutePolicy::v1().decide(&ctx).expect_err("aborta");
        assert!(matches!(
            error,
            RouteError::Aborted {
                class: ErrorClass::BadRequest,
                ..
            }
        ));
    }

    #[test]
    fn transient_error_prefers_same_candidate_within_retry_budget() {
        let mut ctx = context(vec![
            candidate("a", Locality::Cloud, 1),
            candidate("b", Locality::Cloud, 2),
        ]);
        ctx.history.push(AttemptRecord {
            candidate_id: "a".to_owned(),
            error: ErrorClass::Timeout,
            retry_after_ms: None,
        });
        let decision = RoutePolicy::v1().decide(&ctx).expect("repete a");
        assert_eq!(decision.candidate.id, "a");
        assert_eq!(decision.reason, RouteReason::RetrySameCandidate);
    }

    #[test]
    fn retries_exhausted_moves_to_next_candidate() {
        let mut ctx = context(vec![
            candidate("a", Locality::Cloud, 1),
            candidate("b", Locality::Cloud, 2),
        ]);
        for _ in 0..2 {
            ctx.history.push(AttemptRecord {
                candidate_id: "a".to_owned(),
                error: ErrorClass::Timeout,
                retry_after_ms: None,
            });
        }
        let decision = RoutePolicy::v1().decide(&ctx).expect("troca para b");
        assert_eq!(decision.candidate.id, "b");
        assert_eq!(decision.reason, RouteReason::Failover);
    }

    #[test]
    fn attempts_limit_terminates() {
        let mut ctx = context(vec![candidate("a", Locality::Cloud, 1)]);
        let policy = RoutePolicy::v1();
        for _ in 0..policy.fallback.effective_max_attempts() {
            ctx.history.push(AttemptRecord {
                candidate_id: "a".to_owned(),
                error: ErrorClass::Server,
                retry_after_ms: None,
            });
        }
        let error = policy.decide(&ctx).expect_err("limite");
        assert!(matches!(error, RouteError::AttemptsExhausted { .. }));
    }

    #[test]
    fn register_failure_opens_a_cooldown_and_success_closes_it() {
        let policy = RoutePolicy::v1();
        let mut cooldowns: Vec<CooldownState> = Vec::new();
        let attempt = AttemptRecord {
            candidate_id: "a".to_owned(),
            error: ErrorClass::RateLimited,
            retry_after_ms: Some(60_000),
        };

        let first_wait = policy.register_failure(&mut cooldowns, &attempt, 10_000);
        assert_eq!(first_wait, 60_000, "Retry-After vence o backoff");
        let state = cooldown::find(&cooldowns, "a").expect("cooldown criado");
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(state.until_ms, 10_000 + policy.fallback.cooldown_ms(1));

        let second_wait = policy.register_failure(&mut cooldowns, &attempt, 20_000);
        assert_eq!(second_wait, 60_000);
        let state = cooldown::find(&cooldowns, "a").expect("cooldown atualizado");
        assert_eq!(state.consecutive_failures, 2);

        policy.register_success(&mut cooldowns, "a");
        assert!(cooldown::find(&cooldowns, "a").is_none());
    }

    #[test]
    fn non_retryable_error_does_not_mark_candidate_unhealthy() {
        let policy = RoutePolicy::v1();
        let mut cooldowns: Vec<CooldownState> = Vec::new();
        let attempt = AttemptRecord {
            candidate_id: "a".to_owned(),
            error: ErrorClass::ContextTooLong,
            retry_after_ms: None,
        };
        policy.register_failure(&mut cooldowns, &attempt, 1_000);
        assert!(
            cooldowns.is_empty(),
            "contexto longo não é falha de saúde do modelo"
        );
    }

    #[test]
    fn empty_candidate_list_is_explicit() {
        let error = RoutePolicy::v1()
            .decide(&context(Vec::new()))
            .expect_err("vazio");
        assert!(error.is_retryable());
    }
}
