//! Estado de cooldown por candidato (puro: o relógio é argumento).

use serde::{Deserialize, Serialize};

/// Candidato fora de rotação até `until_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CooldownState {
    /// Id do candidato.
    pub candidate_id: String,
    /// Falhas seguidas sem sucesso (alimenta o backoff do cooldown).
    pub consecutive_failures: u32,
    /// Fim do cooldown (ms, mesmo relógio de `RouteContext::now_ms`).
    pub until_ms: u64,
}

impl CooldownState {
    /// Em cooldown no instante `now_ms`?
    pub fn is_active(&self, now_ms: u64) -> bool {
        now_ms < self.until_ms
    }
}

/// Procura o cooldown de um candidato.
pub fn find<'a>(cooldowns: &'a [CooldownState], id: &str) -> Option<&'a CooldownState> {
    cooldowns.iter().find(|c| c.candidate_id == id)
}

/// Remove o cooldown de um candidato após sucesso.
pub fn record_success(cooldowns: &mut Vec<CooldownState>, id: &str) {
    cooldowns.retain(|c| c.candidate_id != id);
}

/// Insere/atualiza o cooldown e mantém o vetor ordenado por id (serialização determinística).
pub(crate) fn upsert(cooldowns: &mut Vec<CooldownState>, state: CooldownState) {
    cooldowns.retain(|c| c.candidate_id != state.candidate_id);
    cooldowns.push(state);
    cooldowns.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_until_the_deadline() {
        let state = CooldownState {
            candidate_id: "a".to_owned(),
            consecutive_failures: 1,
            until_ms: 1_000,
        };
        assert!(state.is_active(999));
        assert!(!state.is_active(1_000));
        assert!(!state.is_active(2_000));
    }

    #[test]
    fn upsert_keeps_one_entry_per_candidate_and_sorted() {
        let mut states = Vec::new();
        upsert(
            &mut states,
            CooldownState {
                candidate_id: "b".to_owned(),
                consecutive_failures: 1,
                until_ms: 10,
            },
        );
        upsert(
            &mut states,
            CooldownState {
                candidate_id: "a".to_owned(),
                consecutive_failures: 1,
                until_ms: 10,
            },
        );
        upsert(
            &mut states,
            CooldownState {
                candidate_id: "b".to_owned(),
                consecutive_failures: 2,
                until_ms: 20,
            },
        );
        assert_eq!(states.len(), 2);
        assert_eq!(states[0].candidate_id, "a");
        assert_eq!(states[1].candidate_id, "b");
        assert_eq!(states[1].consecutive_failures, 2);
        assert_eq!(states[1].until_ms, 20);
    }

    #[test]
    fn success_removes_the_entry() {
        let mut states = vec![CooldownState {
            candidate_id: "a".to_owned(),
            consecutive_failures: 3,
            until_ms: 99,
        }];
        record_success(&mut states, "a");
        assert!(states.is_empty());
        assert!(find(&states, "a").is_none());
    }
}
