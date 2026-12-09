//! Vários **processos do SO** (não threads) escrevendo concorrentemente no MESMO `run_id`
//! (ADR-010, Grill Me: "só 4 threads num processo foram testadas").
//!
//! Sem binário auxiliar: o pai re-executa o próprio executável de teste (`current_exe`) filtrando
//! pelo teste `child_writer`, que só faz algo quando `KIT_FSM_CHILD_DB` está definido. Cada filho
//! abre a sua conexão, espera o arquivo "go" (para largarem juntos) e faz N appends, imprimindo as
//! `seq` recebidas. O pai confere unicidade, contiguidade e que nenhum evento se perdeu.

// Crate de teste de integração: helpers fora de `#[test]` também podem usar unwrap/panic.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use kit_fsm::{EventStore, Seq};
use kit_fsm_sqlite::SqliteEventStore;

const ENV_DB: &str = "KIT_FSM_CHILD_DB";
const ENV_RUN: &str = "KIT_FSM_CHILD_RUN";
const ENV_ID: &str = "KIT_FSM_CHILD_ID";
const ENV_N: &str = "KIT_FSM_CHILD_N";
const ENV_GO: &str = "KIT_FSM_CHILD_GO";
const MARK: &str = "CHILD_SEQS:";

/// Papel de filho. Rodado normalmente (sem as variáveis) é um teste vazio que passa.
#[test]
fn child_writer() {
    let Ok(db) = std::env::var(ENV_DB) else {
        return;
    };
    let run = std::env::var(ENV_RUN).unwrap();
    let id: usize = std::env::var(ENV_ID).unwrap().parse().unwrap();
    let n: usize = std::env::var(ENV_N).unwrap().parse().unwrap();
    let go = PathBuf::from(std::env::var(ENV_GO).unwrap());

    let mut store = SqliteEventStore::open(&db).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !go.exists() {
        assert!(Instant::now() < deadline, "o pai nunca liberou a largada");
        std::thread::sleep(Duration::from_millis(1));
    }
    let seqs: Vec<Seq> = (0..n)
        .map(|i| {
            store
                .append(&run, &serde_json::json!({"proc": id, "i": i}))
                .unwrap()
        })
        .collect();
    let line: Vec<String> = seqs.iter().map(ToString::to_string).collect();
    println!("{MARK}{}", line.join(","));
}

struct ChildOutput {
    id: usize,
    seqs: Vec<Seq>,
}

/// Sobe `procs` processos escrevendo `per_proc` eventos cada um em `run` do arquivo `db`.
fn run_children(db: &Path, run: &str, procs: usize, per_proc: usize) -> Vec<ChildOutput> {
    let go = db.with_extension("go");
    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..procs)
        .map(|id| {
            let child = Command::new(&exe)
                .args(["--exact", "child_writer", "--nocapture", "--test-threads=1"])
                .env(ENV_DB, db)
                .env(ENV_RUN, run)
                .env(ENV_ID, id.to_string())
                .env(ENV_N, per_proc.to_string())
                .env(ENV_GO, &go)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            (id, child)
        })
        .collect();

    // Dá tempo de todos abrirem a conexão e ficarem no laço de espera, depois larga.
    std::thread::sleep(Duration::from_millis(300));
    std::fs::write(&go, b"go").unwrap();

    children
        .into_iter()
        .map(|(id, child)| {
            let out = child.wait_with_output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success(),
                "filho {id} falhou ({}):\n{stdout}\n{stderr}",
                out.status
            );
            let line = stdout
                .lines()
                // o libtest imprime "test child_writer ... " antes, na mesma linha (--nocapture)
                .find_map(|l| l.split_once(MARK).map(|(_, rest)| rest.trim()))
                .unwrap_or_else(|| panic!("filho {id} não imprimiu {MARK}:\n{stdout}\n{stderr}"));
            let seqs = line.split(',').map(|s| s.parse().unwrap()).collect();
            ChildOutput { id, seqs }
        })
        .collect()
}

#[test]
fn separate_os_processes_appending_to_the_same_run_never_repeat_or_skip_a_seq() {
    const PROCS: usize = 3;
    const PER_PROC: usize = 1500;
    const RUN: &str = "shared-run";

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.db");
    // O pai cria o esquema antes de largar os filhos (a corrida de interesse é a de appends).
    SqliteEventStore::open(&db).unwrap();

    let started = Instant::now();
    let outputs = run_children(&db, RUN, PROCS, PER_PROC);
    let elapsed = started.elapsed();

    // 1) Cada filho recebeu seqs estritamente crescentes (a ordem dele é preservada).
    for out in &outputs {
        assert_eq!(out.seqs.len(), PER_PROC, "filho {}", out.id);
        assert!(
            out.seqs.windows(2).all(|w| w[0] < w[1]),
            "filho {}: seqs fora de ordem: {:?}",
            out.id,
            out.seqs
        );
    }

    // 2) A união é exatamente 1..=total: sem repetição entre processos e sem buraco.
    let total = PROCS * PER_PROC;
    let mut all: Vec<Seq> = outputs.iter().flat_map(|o| o.seqs.clone()).collect();
    all.sort_unstable();
    let expected: Vec<Seq> = (1..=total as Seq).collect();
    assert_eq!(all, expected, "seqs devolvidas: únicas e contíguas");

    // 3) O log reflete o mesmo: em ordem, contíguo, e cada payload casa com a seq que o seu
    //    autor recebeu (nada foi sobrescrito ou trocado de dono).
    let store = SqliteEventStore::open(&db).unwrap();
    let log = store.load(RUN).unwrap();
    assert_eq!(log.len(), total);
    assert_eq!(store.event_count(RUN).unwrap(), total as u64);
    for (pos, (seq, event)) in log.iter().enumerate() {
        assert_eq!(*seq, pos as Seq + 1, "log sem buraco");
        let proc_id = event["proc"].as_u64().unwrap() as usize;
        let i = event["i"].as_u64().unwrap() as usize;
        assert_eq!(
            outputs[proc_id].seqs[i], *seq,
            "evento ({proc_id},{i}) está na seq errada"
        );
    }

    // 4) Informativo (não é asserção — o escalonador do SO não garante intercalação, e uma
    //    execução totalmente serial também teria PROCS-1 trocas): quanto a disputa foi real.
    let interleaved = log
        .windows(2)
        .filter(|w| w[0].1["proc"] != w[1].1["proc"])
        .count();
    eprintln!(
        "multiprocess: {total} appends em {elapsed:?}, {interleaved} trocas de processo no log"
    );

    // 5) Continua numerando de onde parou.
    let mut store = store;
    assert_eq!(
        store.append(RUN, &serde_json::json!("depois")).unwrap(),
        total as Seq + 1
    );
}

#[test]
fn two_processes_on_different_runs_in_the_same_file_stay_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.db");
    SqliteEventStore::open(&db).unwrap();

    // Dois conjuntos de filhos, em runs distintas, largados pelo mesmo arquivo "go" seria
    // acoplar demais: roda em sequência e confere que cada run começa em 1.
    let a = run_children(&db, "run-a", 2, 30);
    std::fs::remove_file(db.with_extension("go")).unwrap();
    let b = run_children(&db, "run-b", 2, 30);

    for (run, outputs) in [("run-a", a), ("run-b", b)] {
        let mut all: Vec<Seq> = outputs.iter().flat_map(|o| o.seqs.clone()).collect();
        all.sort_unstable();
        assert_eq!(all, (1..=60).collect::<Vec<Seq>>(), "{run}");
    }
    let store = SqliteEventStore::open(&db).unwrap();
    assert_eq!(store.list_runs().unwrap(), ["run-a", "run-b"]);
}
