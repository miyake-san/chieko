//! Testes de arquivo: persistência entre aberturas, isolamento entre runs, concorrência e
//! corrupção do log.

use kit_fsm::{EventStore, Seq, StoreError};
use kit_fsm_sqlite::SqliteEventStore;

#[test]
fn persists_after_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.db");

    {
        let mut store = SqliteEventStore::open(&path).unwrap();
        assert_eq!(
            store
                .append(
                    "run-1",
                    &serde_json::json!({"type": "Started", "query": "rust"})
                )
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .append(
                    "run-1",
                    &serde_json::json!({"type": "Finished", "hits": [1, 2]})
                )
                .unwrap(),
            2
        );
    } // "fecha" (drop) — nada é mantido em memória

    let mut store = SqliteEventStore::open(&path).unwrap();
    let log = store.load("run-1").unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].0, 1);
    assert_eq!(
        log[0].1,
        serde_json::json!({"type": "Started", "query": "rust"})
    );
    assert_eq!(log[1].0, 2);
    assert_eq!(
        log[1].1,
        serde_json::json!({"type": "Finished", "hits": [1, 2]})
    );
    assert_eq!(store.event_count("run-1").unwrap(), 2);
    assert_eq!(store.list_runs().unwrap(), ["run-1"]);

    // Continua numerando de onde parou.
    assert_eq!(store.append("run-1", &serde_json::json!(3)).unwrap(), 3);
}

#[test]
fn runs_are_isolated_and_unknown_run_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = SqliteEventStore::open(dir.path().join("events.db")).unwrap();

    store.append("a", &serde_json::json!("a1")).unwrap();
    store.append("b", &serde_json::json!("b1")).unwrap();
    store.append("b", &serde_json::json!("b2")).unwrap();

    assert_eq!(store.load("a").unwrap().len(), 1);
    assert_eq!(store.load("b").unwrap().len(), 2);
    assert!(store.load("c").unwrap().is_empty());
    assert_eq!(store.event_count("c").unwrap(), 0);
    assert_eq!(store.list_runs().unwrap(), ["a", "b"]);

    // Cada run começa em 1.
    assert_eq!(store.append("a", &serde_json::json!("a2")).unwrap(), 2);
    assert_eq!(store.append("c", &serde_json::json!("c1")).unwrap(), 1);
}

#[test]
fn concurrent_connections_never_repeat_or_skip_a_seq() {
    const THREADS: usize = 4;
    const PER_THREAD: usize = 50;
    const RUN: &str = "shared";

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.db");
    // Cria o esquema antes de as threads abrirem as suas conexões.
    SqliteEventStore::open(&path).unwrap();

    let handles: Vec<_> = (0..THREADS)
        .map(|thread| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut store = SqliteEventStore::open(&path).unwrap();
                (0..PER_THREAD)
                    .map(|i| store.append(RUN, &serde_json::json!({"thread": thread, "i": i})))
                    .collect::<Result<Vec<Seq>, StoreError>>()
                    .unwrap()
            })
        })
        .collect();

    let mut seqs: Vec<Seq> = handles
        .into_iter()
        .flat_map(|handle| handle.join().unwrap())
        .collect();
    seqs.sort_unstable();
    let expected: Vec<Seq> = (1..=(THREADS * PER_THREAD) as Seq).collect();
    assert_eq!(seqs, expected, "seqs devolvidos: únicos e contíguos");

    let store = SqliteEventStore::open(&path).unwrap();
    let log = store.load(RUN).unwrap();
    let logged: Vec<Seq> = log.iter().map(|(seq, _)| *seq).collect();
    assert_eq!(logged, expected, "log em ordem, sem buraco");
    assert_eq!(store.event_count(RUN).unwrap(), expected.len() as u64);
    // Cada evento é o de um append (sem mistura de payloads).
    for (_, event) in &log {
        assert!(event.get("thread").is_some() && event.get("i").is_some());
    }
}

#[test]
fn corrupt_json_is_a_codec_error_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.db");
    {
        let mut store = SqliteEventStore::open(&path).unwrap();
        store
            .append("run-1", &serde_json::json!({"ok": true}))
            .unwrap();
    }
    // Simula log corrompido por fora (bug de outro escritor, edição manual…).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', 2, '{nope')",
            [],
        )
        .unwrap();
    }

    let store = SqliteEventStore::open(&path).unwrap();
    match store.load("run-1") {
        Err(StoreError::Codec(err)) => {
            assert!(err.is_syntax() || err.is_eof(), "erro de codec: {err}");
        }
        other => panic!("esperava StoreError::Codec, veio {other:?}"),
    }
}

#[test]
fn open_creates_missing_parent_directories() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a/b/c/events.db");
    let mut store = SqliteEventStore::open(&path).unwrap();
    store.append("r", &serde_json::json!(1)).unwrap();
    assert!(path.exists());
}
