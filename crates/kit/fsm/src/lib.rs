//! Núcleo **sans-IO** para processos determinísticos.
//!
//! Ideia (docs/research/ldr-rust-fsm-byok-vs-tool-classificador.md §3): a lógica é uma função pura
//! `reduce(state, event) -> (state', effects)`. Nada aqui faz I/O. Quem executa os efeitos (LLM,
//! rede, disco) está **fora** e devolve o resultado como um novo evento, gravado num log
//! append-only. Replay = reaplicar o log, sem chamar o mundo externo.
//!
//! Peças:
//!
//! - [`Machine`]: o reducer puro.
//! - [`EventStore`]: porta de persistência do log (há [`MemoryStore`] para testes).
//! - [`Run`]: aplica eventos, persiste-os e devolve os efeitos pendentes.
//! - [`effect_id`]: id **determinístico** de efeito (`hash(run, seq, idx)`) — chave de
//!   idempotência para executores at-least-once.
//!
//! Este crate é genérico de propósito: não conhece pesquisa, LLM nem Chieko.

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{fmt, marker::PhantomData};

/// Posição de um evento no log de uma execução (começa em 1).
pub type Seq = u64;

/// Reducer puro. Não pode fazer I/O, ler relógio nem gerar aleatoriedade: tudo que for
/// não-determinístico entra como [`Machine::Event`].
pub trait Machine {
    /// Estado da máquina. É sempre **derivado** do log.
    type State: Clone;
    /// Evento gravado no log.
    type Event: Serialize + DeserializeOwned + Clone;
    /// Intenção de efeito colateral, descrita como dado.
    type Effect: Clone;
    /// Violação de invariante (transição inválida).
    type Error: std::error::Error + 'static;

    /// Estado de partida.
    fn initial() -> Self::State;

    /// Aplica `event` a `state`. Deve ser total e determinística.
    ///
    /// # Errors
    ///
    /// Devolve `Self::Error` se o evento não é válido para o estado atual.
    fn reduce(state: &Self::State, event: &Self::Event) -> Result<Transition<Self>, Self::Error>;
}

/// Resultado de um passo do reducer: novo estado + efeitos a executar.
pub type Transition<M> = (<M as Machine>::State, Vec<<M as Machine>::Effect>);

/// Erros de execução/replay.
#[derive(Debug, thiserror::Error)]
pub enum FsmError<E: std::error::Error + 'static> {
    /// O reducer rejeitou um evento.
    #[error("transição inválida no evento #{seq}: {source}")]
    Reducer {
        /// Posição do evento no log.
        seq: Seq,
        /// Erro do reducer.
        #[source]
        source: E,
    },
    /// Falha da camada de persistência.
    #[error("event store: {0}")]
    Store(#[from] StoreError),
}

/// Erros de [`EventStore`].
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Falha de (de)serialização de um evento.
    #[error("serialização: {0}")]
    Codec(#[from] serde_json::Error),
    /// Outra falha do backend (SQLite, Postgres…), já descrita em texto.
    #[error("backend: {0}")]
    Backend(String),
}

/// Log append-only de eventos por execução. Eventos são guardados como JSON para que backends
/// diferentes (memória, SQLite, Postgres) compartilhem o mesmo formato.
pub trait EventStore {
    /// Acrescenta um evento e devolve a sua posição.
    ///
    /// # Errors
    ///
    /// Falha de backend ou de serialização.
    fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError>;

    /// Carrega todos os eventos da execução, em ordem.
    ///
    /// # Errors
    ///
    /// Falha de backend.
    fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError>;
}

/// [`EventStore`] em memória (testes e protótipos).
#[derive(Debug, Default, Clone)]
pub struct MemoryStore {
    runs: std::collections::BTreeMap<String, Vec<serde_json::Value>>,
}

impl EventStore for MemoryStore {
    fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError> {
        let log = self.runs.entry(run.to_owned()).or_default();
        log.push(event.clone());
        Ok(log.len() as Seq)
    }

    fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
        Ok(self
            .runs
            .get(run)
            .map(|log| {
                log.iter()
                    .enumerate()
                    .map(|(i, e)| (i as Seq + 1, e.clone()))
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// Identificador determinístico de um efeito: `sha256("kit-fsm-effect\0run\0seq\0idx")`,
/// 16 bytes em hexadecimal. O mesmo `(run, seq, idx)` gera sempre o mesmo id, então um executor
/// at-least-once pode deduplicar com `UNIQUE(effect_id)`.
#[must_use]
pub fn effect_id(run: &str, seq: Seq, idx: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"kit-fsm-effect\0");
    hasher.update(run.as_bytes());
    hasher.update(b"\0");
    hasher.update(seq.to_be_bytes());
    hasher.update((idx as u64).to_be_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .take(16)
        .fold(String::with_capacity(32), |mut acc, byte| {
            use fmt::Write as _;
            let _ = write!(acc, "{byte:02x}");
            acc
        })
}

/// Efeito acompanhado do seu id determinístico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending<F> {
    /// Id estável (veja [`effect_id`]).
    pub id: String,
    /// O efeito a executar.
    pub effect: F,
}

/// Uma execução: estado derivado + log.
pub struct Run<M: Machine, S: EventStore> {
    id: String,
    store: S,
    state: M::State,
    last_seq: Seq,
    pending: Vec<Pending<M::Effect>>,
    _machine: PhantomData<M>,
}

impl<M: Machine, S: EventStore> fmt::Debug for Run<M, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Run")
            .field("id", &self.id)
            .field("last_seq", &self.last_seq)
            .field("pending", &self.pending.len())
            .finish_non_exhaustive()
    }
}

impl<M: Machine, S: EventStore> Run<M, S> {
    /// Abre (ou retoma) a execução `id` reaplicando o log existente.
    ///
    /// Os efeitos pendentes são os emitidos pelo **último** evento: após uma queda, o executor
    /// os reenvia (at-least-once) usando [`Pending::id`] como chave de idempotência.
    ///
    /// # Errors
    ///
    /// [`FsmError::Store`] se o log não pode ser lido/decodificado; [`FsmError::Reducer`] se o
    /// log contém uma transição inválida.
    pub fn open(id: impl Into<String>, store: S) -> Result<Self, FsmError<M::Error>> {
        let id = id.into();
        let mut state = M::initial();
        let mut pending = Vec::new();
        let mut last_seq = 0;
        for (seq, raw) in store.load(&id)? {
            let event: M::Event = serde_json::from_value(raw).map_err(StoreError::from)?;
            let (next, effects) =
                M::reduce(&state, &event).map_err(|source| FsmError::Reducer { seq, source })?;
            state = next;
            pending = tag(&id, seq, effects);
            last_seq = seq;
        }
        Ok(Self {
            id,
            store,
            state,
            last_seq,
            pending,
            _machine: PhantomData,
        })
    }

    /// Valida `event` contra o estado, grava-o no log e devolve os efeitos que ele gerou.
    ///
    /// O evento só é gravado **depois** de o reducer aceitá-lo: o log nunca contém transições
    /// inválidas.
    ///
    /// # Errors
    ///
    /// Veja [`Run::open`].
    pub fn apply(&mut self, event: &M::Event) -> Result<&[Pending<M::Effect>], FsmError<M::Error>> {
        let seq = self.last_seq + 1;
        let (next, effects) =
            M::reduce(&self.state, event).map_err(|source| FsmError::Reducer { seq, source })?;
        let stored = self.store.append(
            &self.id,
            &serde_json::to_value(event).map_err(StoreError::from)?,
        )?;
        debug_assert_eq!(stored, seq, "o store deve numerar eventos sequencialmente");
        self.state = next;
        self.last_seq = stored;
        self.pending = tag(&self.id, stored, effects);
        Ok(&self.pending)
    }

    /// Estado atual (derivado do log).
    #[must_use]
    pub fn state(&self) -> &M::State {
        &self.state
    }

    /// Efeitos ainda não confirmados (emitidos pelo último evento).
    #[must_use]
    pub fn pending(&self) -> &[Pending<M::Effect>] {
        &self.pending
    }

    /// Posição do último evento aplicado (0 = log vazio).
    #[must_use]
    pub fn last_seq(&self) -> Seq {
        self.last_seq
    }

    /// Devolve o store (útil para inspecionar o log em testes).
    #[must_use]
    pub fn into_store(self) -> S {
        self.store
    }
}

fn tag<F>(run: &str, seq: Seq, effects: Vec<F>) -> Vec<Pending<F>> {
    effects
        .into_iter()
        .enumerate()
        .map(|(idx, effect)| Pending {
            id: effect_id(run, seq, idx),
            effect,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    /// Mini-máquina: busca → resultado → fim. O "resultado da busca" é não-determinístico, então
    /// chega como evento.
    struct Mini;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Phase {
        Idle,
        Searching,
        Done(String),
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    enum Ev {
        Started { query: String },
        SearchReturned { hit: String },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Fx {
        Search(String),
    }

    #[derive(Debug, thiserror::Error)]
    #[error("evento {0} inválido em {1}")]
    struct Invalid(&'static str, &'static str);

    impl Machine for Mini {
        type State = Phase;
        type Event = Ev;
        type Effect = Fx;
        type Error = Invalid;

        fn initial() -> Phase {
            Phase::Idle
        }

        fn reduce(state: &Phase, event: &Ev) -> Result<(Phase, Vec<Fx>), Invalid> {
            match (state, event) {
                (Phase::Idle, Ev::Started { query }) => {
                    Ok((Phase::Searching, vec![Fx::Search(query.clone())]))
                }
                (Phase::Searching, Ev::SearchReturned { hit }) => {
                    Ok((Phase::Done(hit.clone()), vec![]))
                }
                (Phase::Idle, Ev::SearchReturned { .. }) => Err(Invalid("SearchReturned", "Idle")),
                (Phase::Searching, Ev::Started { .. }) => Err(Invalid("Started", "Searching")),
                (Phase::Done(_), _) => Err(Invalid("qualquer", "Done")),
            }
        }
    }

    #[test]
    fn effect_ids_are_stable_and_distinct() {
        let a = effect_id("r1", 1, 0);
        assert_eq!(a, effect_id("r1", 1, 0));
        assert_eq!(a.len(), 32);
        assert_ne!(a, effect_id("r1", 1, 1));
        assert_ne!(a, effect_id("r1", 2, 0));
        assert_ne!(a, effect_id("r2", 1, 0));
    }

    #[test]
    fn apply_emits_effects_and_persists() {
        let mut run = Run::<Mini, _>::open("r1", MemoryStore::default()).unwrap();
        let fx = run
            .apply(&Ev::Started {
                query: "rust".into(),
            })
            .unwrap();
        assert_eq!(fx.len(), 1);
        assert_eq!(fx[0].effect, Fx::Search("rust".into()));
        assert_eq!(fx[0].id, effect_id("r1", 1, 0));
        assert_eq!(run.state(), &Phase::Searching);
        assert_eq!(run.last_seq(), 1);
    }

    #[test]
    fn invalid_transition_is_rejected_and_not_logged() {
        let mut run = Run::<Mini, _>::open("r1", MemoryStore::default()).unwrap();
        let err = run
            .apply(&Ev::SearchReturned { hit: "x".into() })
            .unwrap_err();
        assert!(matches!(err, FsmError::Reducer { seq: 1, .. }));
        assert_eq!(run.last_seq(), 0);
        assert!(run.into_store().load("r1").unwrap().is_empty());
    }

    #[test]
    fn reopen_replays_state_and_pending_effects_without_io() {
        let mut run = Run::<Mini, _>::open("r1", MemoryStore::default()).unwrap();
        run.apply(&Ev::Started {
            query: "rust".into(),
        })
        .unwrap();
        let before = run.pending().to_vec();
        let store = run.into_store();

        // "crash": reabre só a partir do log.
        let reopened = Run::<Mini, _>::open("r1", store).unwrap();
        assert_eq!(reopened.state(), &Phase::Searching);
        assert_eq!(
            reopened.pending(),
            before.as_slice(),
            "mesmos ids → idempotência"
        );
        assert_eq!(reopened.last_seq(), 1);
    }

    #[test]
    fn replay_is_deterministic() {
        let events = [
            Ev::Started { query: "q".into() },
            Ev::SearchReturned { hit: "h".into() },
        ];
        let mut a = Run::<Mini, _>::open("r", MemoryStore::default()).unwrap();
        for e in &events {
            a.apply(e).unwrap();
        }
        let replayed = Run::<Mini, _>::open("r", a.into_store()).unwrap();
        assert_eq!(replayed.state(), &Phase::Done("h".into()));
        assert!(replayed.pending().is_empty());
    }

    #[test]
    fn runs_are_isolated() {
        let mut store = MemoryStore::default();
        store.append("a", &serde_json::json!(1)).unwrap();
        assert!(store.load("b").unwrap().is_empty());
        assert_eq!(store.load("a").unwrap().len(), 1);
    }
}
