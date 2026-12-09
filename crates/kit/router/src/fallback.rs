//! Política de retry/fallback/cooldown. O backoff é calculado com `backon`, **sem jitter** (decisões
//! precisam ser reproduzíveis; jitter, se desejado, é responsabilidade de quem executa a espera).

use std::time::Duration;

use backon::{BackoffBuilder, ExponentialBuilder};
use serde::{Deserialize, Serialize};

/// Teto absoluto de tentativas por requisição, independente da configuração: garante terminação.
pub const HARD_MAX_ATTEMPTS: u32 = 16;

/// Classe do erro, já normalizada pelo chamador (ex.: a partir de um erro de provider).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    /// 429.
    RateLimited,
    /// Timeout.
    Timeout,
    /// 5xx.
    Server,
    /// Rede/TLS.
    Transport,
    /// 401/403: o candidato não serve; troca.
    Auth,
    /// Entrada maior que o contexto do candidato; troca.
    ContextTooLong,
    /// Saída fora do contrato (JSON/schema inválido).
    Contract,
    /// 4xx de requisição inválida: não adianta trocar de modelo.
    BadRequest,
    /// Negado por política/segurança.
    PolicyDenied,
    /// Não classificado.
    Unknown,
}

impl ErrorClass {
    /// Vale repetir no mesmo candidato (após backoff).
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited | Self::Timeout | Self::Server | Self::Transport
        )
    }

    /// A falha indica problema do candidato (merece cooldown).
    pub fn marks_unhealthy(self) -> bool {
        self.is_retryable() || self == Self::Auth
    }
}

/// Uma tentativa que falhou.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptRecord {
    /// Candidato usado.
    pub candidate_id: String,
    /// Classe do erro.
    pub error: ErrorClass,
    /// `Retry-After` informado pelo servidor, em ms.
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
}

/// Parâmetros de um backoff exponencial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BackoffSpec {
    /// Primeiro atraso.
    pub min_delay_ms: u64,
    /// Teto do atraso.
    pub max_delay_ms: u64,
    /// Fator de crescimento (≥ 1; valores inválidos viram 1).
    pub factor: f32,
}

impl BackoffSpec {
    /// Atraso do `step`-ésimo passo (0 = primeiro), calculado com `backon`. Nunca excede
    /// `max(max_delay_ms, min_delay_ms)` e termina em tempo constante para qualquer `step`:
    /// o agendador é limitado a [`HARD_MAX_ATTEMPTS`] passos antes de ser consultado, então
    /// `step` gigante não itera (bug anterior: `nth(u32::MAX)` travava por ~60 s).
    pub fn delay_ms(&self, step: u32) -> u64 {
        let max = self.max_delay_ms.max(self.min_delay_ms);
        let factor = if self.factor.is_finite() {
            self.factor.max(1.0)
        } else {
            1.0
        };
        let limit = HARD_MAX_ATTEMPTS as usize;
        let mut schedule = ExponentialBuilder::default()
            .with_min_delay(Duration::from_millis(self.min_delay_ms))
            .with_max_delay(Duration::from_millis(max))
            .with_factor(factor)
            .with_max_times(limit)
            .build();
        let step = usize::try_from(step).unwrap_or(limit).min(limit - 1);
        let delay = schedule.nth(step).unwrap_or(Duration::from_millis(max));
        u64::try_from(delay.as_millis())
            .unwrap_or(u64::MAX)
            .min(max)
    }
}

/// Retry, fallback e cooldown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackPolicy {
    /// Máximo de tentativas por requisição (limitado por [`HARD_MAX_ATTEMPTS`]).
    pub max_attempts: u32,
    /// Repetições no mesmo candidato antes de trocar.
    pub max_retries_per_candidate: u32,
    /// Espera entre repetições.
    pub retry_backoff: BackoffSpec,
    /// Duração do cooldown após falhas do candidato.
    pub cooldown_backoff: BackoffSpec,
    /// Trocar de modelo após erro de contrato (JSON/schema)? Padrão `false`: erro é aborto explícito.
    pub fallback_on_contract_error: bool,
    /// Trocar de modelo após erro não classificado? Padrão `false`.
    pub fallback_on_unknown: bool,
}

impl Default for FallbackPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            max_retries_per_candidate: 1,
            retry_backoff: BackoffSpec {
                min_delay_ms: 500,
                max_delay_ms: 8_000,
                factor: 2.0,
            },
            cooldown_backoff: BackoffSpec {
                min_delay_ms: 30_000,
                max_delay_ms: 600_000,
                factor: 2.0,
            },
            fallback_on_contract_error: false,
            fallback_on_unknown: false,
        }
    }
}

impl FallbackPolicy {
    /// Tentativas efetivas (`1..=HARD_MAX_ATTEMPTS`).
    pub fn effective_max_attempts(&self) -> u32 {
        self.max_attempts.clamp(1, HARD_MAX_ATTEMPTS)
    }

    /// Espera antes da repetição `retry_index` (0 = primeira repetição), respeitando `Retry-After`.
    pub fn retry_delay_ms(&self, retry_index: u32, retry_after_ms: Option<u64>) -> u64 {
        self.retry_backoff
            .delay_ms(retry_index)
            .max(retry_after_ms.unwrap_or(0))
    }

    /// Duração do cooldown após `consecutive_failures` falhas seguidas (≥ 1).
    pub fn cooldown_ms(&self, consecutive_failures: u32) -> u64 {
        self.cooldown_backoff
            .delay_ms(consecutive_failures.saturating_sub(1))
    }

    /// Esta classe encerra a requisição sem trocar de modelo?
    pub fn is_abort(&self, class: ErrorClass) -> bool {
        match class {
            ErrorClass::BadRequest | ErrorClass::PolicyDenied => true,
            ErrorClass::Contract => !self.fallback_on_contract_error,
            ErrorClass::Unknown => !self.fallback_on_unknown,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_is_capped() {
        let b = BackoffSpec {
            min_delay_ms: 100,
            max_delay_ms: 1_000,
            factor: 2.0,
        };
        let delays: Vec<u64> = (0..6).map(|i| b.delay_ms(i)).collect();
        assert_eq!(delays, [100, 200, 400, 800, 1_000, 1_000]);
        assert_eq!(b.delay_ms(u32::MAX), 1_000);
    }

    #[test]
    fn invalid_specs_do_not_panic_or_exceed_cap() {
        for factor in [f32::NAN, f32::INFINITY, 0.0, -3.0] {
            let b = BackoffSpec {
                min_delay_ms: 50,
                max_delay_ms: 10,
                factor,
            };
            for step in [0, 1, 50] {
                assert_eq!(b.delay_ms(step), 50, "factor={factor}");
            }
        }
    }

    #[test]
    fn retry_after_wins_when_larger() {
        let p = FallbackPolicy::default();
        assert_eq!(p.retry_delay_ms(0, Some(60_000)), 60_000);
        assert_eq!(p.retry_delay_ms(0, Some(1)), 500);
    }

    #[test]
    fn attempts_are_hard_capped() {
        let p = FallbackPolicy {
            max_attempts: 10_000,
            ..FallbackPolicy::default()
        };
        assert_eq!(p.effective_max_attempts(), HARD_MAX_ATTEMPTS);
        assert_eq!(
            FallbackPolicy {
                max_attempts: 0,
                ..FallbackPolicy::default()
            }
            .effective_max_attempts(),
            1
        );
    }
}
