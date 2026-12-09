//! Integração com [`kit_fsm::Run`]: a máquina mínima é definida aqui, o log vive em SQLite.

use kit_fsm::{EventStore, FsmError, Machine, Pending, Run, StoreError, effect_id};
use kit_fsm_sqlite::SqliteEventStore;
use serde::{Deserialize, Serialize};

/// Mini-máquina: `Idle --Started--> Working(n) --Ticked--> Working(n+1) --Finished--> Done`.
struct Demo;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Idle,
    Working(u32),
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Ev {
    Started,
    Ticked,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fx {
    Persist { step: u32 },
}

#[derive(Debug)]
struct Invalid(&'static str);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "evento inválido: {}", self.0)
    }
}

impl std::error::Error for Invalid {}

impl Machine for Demo {
    type State = Phase;
    type Event = Ev;
    type Effect = Fx;
    type Error = Invalid;

    fn initial() -> Phase {
        Phase::Idle
    }

    fn reduce(state: &Phase, event: &Ev) -> Result<(Phase, Vec<Fx>), Invalid> {
        match (state, event) {
            (Phase::Idle, Ev::Started) => Ok((Phase::Working(0), vec![Fx::Persist { step: 0 }])),
            (Phase::Working(n), Ev::Ticked) => {
                Ok((Phase::Working(n + 1), vec![Fx::Persist { step: n + 1 }]))
            }
            (Phase::Working(_), Ev::Finished) => Ok((Phase::Done, vec![])),
            (Phase::Idle, _) => Err(Invalid("esperava Started")),
            (Phase::Done, _) => Err(Invalid("run já terminou")),
            (Phase::Working(_), Ev::Started) => Err(Invalid("já iniciado")),
        }
    }
}

#[test]
fn state_and_pending_effects_survive_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fsm.db");

    let (before_pending, last_seq) = {
        let store = SqliteEventStore::open(&path).unwrap();
        let mut run = Run::<Demo, _>::open("run-1", store).unwrap();
        run.apply(&Ev::Started).unwrap();
        run.apply(&Ev::Ticked).unwrap();
        assert_eq!(run.state(), &Phase::Working(1));
        let pending: Vec<Pending<Fx>> = run.pending().to_vec();
        assert_eq!(
            pending,
            [Pending {
                id: effect_id("run-1", 2, 0),
                effect: Fx::Persist { step: 1 },
            }]
        );
        (pending, run.last_seq())
        // `run` é dropado sem "shutdown": o log em SQLite é tudo o que sobra.
    };

    let reopened = Run::<Demo, _>::open("run-1", SqliteEventStore::open(&path).unwrap()).unwrap();
    assert_eq!(reopened.state(), &Phase::Working(1));
    assert_eq!(
        reopened.pending(),
        before_pending.as_slice(),
        "mesmos efeitos e mesmos ids → reenvio idempotente"
    );
    assert_eq!(reopened.last_seq(), last_seq);

    // O replay não chama o mundo externo, e a execução continua de onde parou.
    let mut reopened = reopened;
    let effects = reopened.apply(&Ev::Finished).unwrap();
    assert!(effects.is_empty());
    assert_eq!(reopened.state(), &Phase::Done);
    let store = reopened.into_store();
    assert_eq!(store.event_count("run-1").unwrap(), 3);
}

#[test]
fn invalid_transition_is_not_logged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fsm.db");
    let store = SqliteEventStore::open(&path).unwrap();
    let mut run = Run::<Demo, _>::open("run-1", store).unwrap();

    let err = run.apply(&Ev::Finished).unwrap_err();
    assert!(matches!(err, FsmError::Reducer { seq: 1, .. }));
    assert_eq!(run.last_seq(), 0);
    let store = run.into_store();
    assert!(store.load("run-1").unwrap().is_empty());

    // Reabrir continua num estado válido.
    let run = Run::<Demo, _>::open("run-1", SqliteEventStore::open(&path).unwrap()).unwrap();
    assert_eq!(run.state(), &Phase::Idle);
}

#[test]
fn runs_on_the_same_file_do_not_interfere() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fsm.db");

    let mut a = Run::<Demo, _>::open("a", SqliteEventStore::open(&path).unwrap()).unwrap();
    a.apply(&Ev::Started).unwrap();
    let mut b = Run::<Demo, _>::open("b", SqliteEventStore::open(&path).unwrap()).unwrap();
    b.apply(&Ev::Started).unwrap();
    b.apply(&Ev::Ticked).unwrap();

    assert_eq!(a.state(), &Phase::Working(0));
    assert_eq!(b.state(), &Phase::Working(1));
    assert_eq!(a.last_seq(), 1);
    assert_eq!(b.last_seq(), 2);
}

#[test]
fn corrupt_log_makes_run_open_fail_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fsm.db");
    {
        let mut run =
            Run::<Demo, _>::open("run-1", SqliteEventStore::open(&path).unwrap()).unwrap();
        run.apply(&Ev::Started).unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', 2, 'nao-e-json')",
            [],
        )
        .unwrap();
    }

    match Run::<Demo, _>::open("run-1", SqliteEventStore::open(&path).unwrap()) {
        Err(FsmError::Store(StoreError::Codec(_))) => {}
        Err(other) => panic!("esperava FsmError::Store(Codec), veio {other:?}"),
        Ok(run) => panic!("abriu um log corrompido: {run:?}"),
    }
}
