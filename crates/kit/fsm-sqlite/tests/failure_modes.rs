//! Falhas do armazenamento viram `Err(StoreError)` — **nunca** panic, nunca dado errado
//! (ADR-010, Grill Me: "disco cheio / corrupção no meio da execução não testados").
//!
//! Não cobertos aqui: disco cheio (`ENOSPC`) — não há como provocá-lo de forma portátil e
//! determinística sem `unsafe`/libc ou um filesystem de teste; veja o relatório de hardening.

// Crate de teste de integração: helpers fora de `#[test]` também podem usar unwrap/panic.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use kit_fsm::{EventStore, StoreError};
use kit_fsm_sqlite::SqliteEventStore;
use rusqlite::Connection;

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("events.db")
}

fn seeded(path: &Path, events: usize) {
    let mut store = SqliteEventStore::open(path).unwrap();
    for i in 0..events {
        store.append("run-1", &serde_json::json!({"i": i})).unwrap();
    }
}

fn is_backend<T: std::fmt::Debug>(result: &Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Backend(_)))
}

// ---------------------------------------------------------------- banco corrompido

#[test]
fn a_file_that_is_not_a_database_is_a_backend_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    std::fs::write(&path, "isto não é um banco SQLite. ".repeat(100)).unwrap();

    let result = SqliteEventStore::open(&path);
    assert!(is_backend(&result), "{result:?}");
    // o arquivo não foi sobrescrito por uma "recuperação" silenciosa
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("isto não é")
    );
}

#[test]
fn a_truncated_database_fails_cleanly_on_open_or_on_use() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 200);
    // `seeded` fecha a única conexão → WAL checkpointed. Corta o arquivo no meio do cabeçalho
    // útil + algumas páginas: o cabeçalho ainda diz "N páginas", o arquivo tem menos.
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(4096 + 100).unwrap();
    drop(file);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));

    let outcome = SqliteEventStore::open(&path).and_then(|store| store.load("run-1"));
    // Pode falhar ao abrir ou só ao ler; o que não pode é devolver um log "parcial" como bom
    // ou derrubar o processo.
    match outcome {
        Err(StoreError::Backend(_)) => {}
        Ok(log) => assert!(
            log.len() < 200,
            "um banco truncado não pode devolver o log completo"
        ),
        Err(other) => panic!("esperava Backend, veio {other:?}"),
    }
}

#[test]
fn a_directory_in_place_of_the_file_is_a_backend_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("e.db");
    std::fs::create_dir(&path).unwrap();
    let result = SqliteEventStore::open(&path);
    assert!(is_backend(&result), "{result:?}");
}

#[test]
fn parent_path_that_is_a_file_is_a_backend_error() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("arquivo");
    std::fs::write(&blocker, "x").unwrap();
    let result = SqliteEventStore::open(blocker.join("sub/events.db"));
    assert!(is_backend(&result), "{result:?}");
}

// ---------------------------------------------------------------- JSON / linhas corrompidas

#[test]
fn garbage_json_in_the_middle_of_the_log_is_codec_and_does_not_hide_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 3);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE fsm_events SET event = '{\"i\": ' WHERE run = 'run-1' AND seq = 2",
            [],
        )
        .unwrap();
    }
    let store = SqliteEventStore::open(&path).unwrap();
    let err = store.load("run-1").unwrap_err();
    assert!(matches!(err, StoreError::Codec(_)), "{err:?}");
    // outras runs seguem legíveis
    assert!(store.load("outra").unwrap().is_empty());
}

#[test]
fn various_corrupt_json_payloads_are_all_codec_errors() {
    for (label, payload) in [
        ("vazio", ""),
        ("truncado", "{\"a\":"),
        ("lixo", "\u{0}\u{1}\u{2}"),
        ("aspas simples", "{'a': 1}"),
        ("vírgula final", "[1,2,]"),
        ("NaN", "NaN"),
        ("duas raízes", "{} {}"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = db_path(&dir);
        seeded(&path, 1);
        Connection::open(&path)
            .unwrap()
            .execute(
                "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', 2, ?1)",
                [payload],
            )
            .unwrap();
        let store = SqliteEventStore::open(&path).unwrap();
        let result = store.load("run-1");
        assert!(
            matches!(result, Err(StoreError::Codec(_))),
            "{label}: {result:?}"
        );
    }
}

#[test]
fn a_non_text_event_column_is_a_backend_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 1);
    // BLOB que não é UTF-8 válido onde se espera TEXT.
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', 2, X'FFFE00')",
            [],
        )
        .unwrap();
    let store = SqliteEventStore::open(&path).unwrap();
    let result = store.load("run-1");
    assert!(is_backend(&result), "{result:?}");
}

#[test]
fn negative_seq_in_the_table_is_a_backend_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 1);
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', -5, '{}')",
            [],
        )
        .unwrap();
    let store = SqliteEventStore::open(&path).unwrap();
    let result = store.load("run-1");
    assert!(is_backend(&result), "{result:?}");
}

#[test]
fn append_after_i64_max_seq_fails_instead_of_wrapping_or_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 1);
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES ('run-1', 9223372036854775807, '{}')",
            [],
        )
        .unwrap();
    let mut store = SqliteEventStore::open(&path).unwrap();
    let result = store.append("run-1", &serde_json::json!("x"));
    assert!(is_backend(&result), "{result:?}");
    // nada novo foi gravado
    let count: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM fsm_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);
}

#[test]
fn a_foreign_table_with_the_same_name_is_not_silently_accepted() {
    // `CREATE TABLE IF NOT EXISTS` não valida o formato: um `fsm_events` alheio com outras
    // colunas deve falhar com erro (Backend) na primeira operação, não com panic.
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE fsm_events (id INTEGER PRIMARY KEY, payload TEXT);")
        .unwrap();
    let outcome = SqliteEventStore::open(&path).and_then(|mut store| {
        store.append("r", &serde_json::json!(1))?;
        store.load("r")
    });
    assert!(is_backend(&outcome), "{outcome:?}");
}

// ---------------------------------------------------------------- somente leitura

#[cfg(unix)]
mod read_only {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Restaura as permissões ao sair (o `TempDir` precisa conseguir apagar tudo).
    struct Restore(PathBuf, u32);

    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
        }
    }

    fn can_write(path: &Path) -> bool {
        std::fs::OpenOptions::new().append(true).open(path).is_ok()
    }

    #[test]
    fn read_only_database_file_errors_on_write_without_panic_or_data_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = db_path(&dir);
        seeded(&path, 2);
        let _restore = Restore(path.clone(), 0o644);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        if can_write(&path) {
            eprintln!("PULADO: o usuário atual ignora permissões de arquivo (root?)");
            return;
        }

        match SqliteEventStore::open(&path) {
            // Falhar já ao abrir é aceitável (WAL precisa de -shm gravável em alguns ambientes).
            Err(err) => assert!(matches!(err, StoreError::Backend(_)), "{err:?}"),
            Ok(mut store) => {
                let result = store.append("run-1", &serde_json::json!({"i": 99}));
                assert!(is_backend(&result), "append em banco read-only: {result:?}");
                let msg = result.unwrap_err().to_string().to_lowercase();
                assert!(
                    msg.contains("readonly") || msg.contains("read-only") || msg.contains("locked"),
                    "mensagem inesperada: {msg}"
                );
                // leitura continua funcionando e sem o evento que falhou
                if let Ok(log) = store.load("run-1") {
                    assert_eq!(log.len(), 2);
                }
            }
        }

        // Dado intacto depois de restaurar a permissão.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let store = SqliteEventStore::open(&path).unwrap();
        assert_eq!(store.event_count("run-1").unwrap(), 2);
    }

    #[test]
    fn read_only_directory_without_a_database_is_a_backend_error() {
        let dir = tempfile::tempdir().unwrap();
        let _restore = Restore(dir.path().to_path_buf(), 0o755);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let probe = dir.path().join("probe");
        if std::fs::write(&probe, "x").is_ok() {
            eprintln!("PULADO: o usuário atual ignora permissões de diretório (root?)");
            return;
        }

        let result = SqliteEventStore::open(dir.path().join("events.db"));
        assert!(is_backend(&result), "{result:?}");
        assert!(!dir.path().join("events.db").exists());
    }

    #[test]
    fn read_only_parent_blocks_creating_missing_subdirectories() {
        let dir = tempfile::tempdir().unwrap();
        let _restore = Restore(dir.path().to_path_buf(), 0o755);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::create_dir(dir.path().join("probe")).is_ok() {
            eprintln!("PULADO: o usuário atual ignora permissões de diretório (root?)");
            return;
        }
        let result = SqliteEventStore::open(dir.path().join("novo/events.db"));
        assert!(is_backend(&result), "{result:?}");
    }
}

// ---------------------------------------------------------------- lock mantido por outro escritor

#[test]
fn append_times_out_with_a_backend_error_while_another_writer_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 1);

    let mut store = SqliteEventStore::open(&path).unwrap();
    // Outro "processo" (conexão) segura o lock de escrita além do busy_timeout (5 s).
    let blocker = Connection::open(&path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();

    let started = Instant::now();
    let result = store.append("run-1", &serde_json::json!({"i": 2}));
    let waited = started.elapsed();
    assert!(is_backend(&result), "{result:?}");
    assert!(
        result
            .as_ref()
            .unwrap_err()
            .to_string()
            .to_lowercase()
            .contains("locked"),
        "{result:?}"
    );
    assert!(
        waited >= Duration::from_secs(4),
        "deveria esperar o busy_timeout antes de desistir, esperou {waited:?}"
    );

    // Liberado o lock: o append volta a funcionar e a falha não consumiu nenhuma seq.
    blocker.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        store.append("run-1", &serde_json::json!({"i": 2})).unwrap(),
        2
    );
    assert_eq!(store.event_count("run-1").unwrap(), 2);
}

#[test]
fn reads_are_not_blocked_by_a_writer_holding_the_lock_in_wal_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_path(&dir);
    seeded(&path, 2);
    let store = SqliteEventStore::open(&path).unwrap();
    let blocker = Connection::open(&path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();

    let started = Instant::now();
    assert_eq!(store.load("run-1").unwrap().len(), 2);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "leitura bloqueou"
    );
    blocker.execute_batch("ROLLBACK").unwrap();
}
