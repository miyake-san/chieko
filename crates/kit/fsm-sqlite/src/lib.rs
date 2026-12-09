//! Backend **SQLite** para o log de eventos do [`kit_fsm`].
//!
//! [`SqliteEventStore`] implementa [`EventStore`]: guarda cada evento como JSON numa tabela
//! append-only (`fsm_events`), numerando por execução (`run`, `seq`). O log é a única fonte de
//! verdade — o estado da [`kit_fsm::Machine`] é sempre derivado dele por replay.
//!
//! Propriedades que o desenho garante:
//!
//! - **Numeração sem buraco e sem repetição**, mesmo com vários processos/conexões escrevendo no
//!   mesmo `run`: cada `append` roda em `BEGIN IMMEDIATE`, calcula `max(seq) + 1` e insere dentro
//!   da mesma transação. O lock de escrita do SQLite serializa as concorrentes.
//! - **WAL + `busy_timeout` 5 s**: leitores não bloqueiam o escritor e uma escrita concorrente
//!   espera em vez de falhar imediatamente com `SQLITE_BUSY` (mesma configuração de
//!   `chieko-store`, KB-9).
//! - **Formato neutro**: o evento é o JSON serializado, então um log gravado por este crate pode
//!   ser lido por qualquer outro backend que fale o mesmo formato (memória, Postgres).
//!
//! Este crate é da camada `kit-*`: não conhece o Chieko nem depende de nenhum `chieko-*`
//! (verificado por `scripts/check-kit-independence.sh`).
//!
//! ```no_run
//! use kit_fsm::EventStore;
//! use kit_fsm_sqlite::SqliteEventStore;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut store = SqliteEventStore::open("fsm-events.db")?;
//! let seq = store.append("run-1", &serde_json::json!({"type": "Started"}))?;
//! assert_eq!(seq, 1);
//! assert_eq!(store.load("run-1")?.len(), 1);
//! # Ok(())
//! # }
//! ```

use std::{path::Path, time::Duration};

use kit_fsm::{EventStore, Seq, StoreError};
use rusqlite::{Connection, TransactionBehavior, params};

/// Versão de esquema gravada em `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// Espera máxima por um lock de escrita (5 s, igual a `chieko-store`).
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// DDL da tabela de eventos. `WITHOUT ROWID` porque a chave primária já é a ordem de leitura
/// (`run`, `seq`); `event` guarda o JSON do evento.
const DDL: &str = "
CREATE TABLE IF NOT EXISTS fsm_events (
  run   TEXT    NOT NULL,
  seq   INTEGER NOT NULL,
  event TEXT    NOT NULL,
  PRIMARY KEY (run, seq)
) WITHOUT ROWID;
";

/// Próxima posição livre do `run` (1 quando o log está vazio).
const SELECT_NEXT_SEQ: &str = "SELECT COALESCE(MAX(seq), 0) + 1 FROM fsm_events WHERE run = ?1";

/// Log de eventos por execução, persistido em SQLite.
///
/// Uma conexão por instância: `SqliteEventStore` é `Send` mas **não** `Sync` (o SQLite é síncrono;
/// servidores `async` devem usá-lo dentro de `spawn_blocking`). Para escrita concorrente, abra uma
/// instância por thread/processo apontando para o mesmo arquivo.
#[derive(Debug)]
pub struct SqliteEventStore {
    conn: Connection,
}

impl SqliteEventStore {
    /// Abre (criando) o arquivo, ativa WAL/`busy_timeout`/`synchronous=NORMAL` e migra o esquema.
    ///
    /// O diretório pai é criado se faltar.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] se o SQLite não abrir ou os PRAGMAs falharem.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                StoreError::Backend(format!("criar diretório {}: {e}", parent.display()))
            })?;
        }
        let conn = Connection::open(path)
            .map_err(|e| StoreError::Backend(format!("abrir {}: {e}", path.display())))?;
        conn.busy_timeout(BUSY_TIMEOUT)
            .map_err(|e| StoreError::Backend(format!("busy_timeout: {e}")))?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))
            .map_err(|e| StoreError::Backend(format!("journal_mode=WAL: {e}")))?;
        Self::finish(conn)
    }

    /// Banco em memória (testes e protótipos).
    ///
    /// `journal_mode=WAL` não existe para bancos em memória, então ele é omitido; os demais
    /// PRAGMAs e o esquema são os mesmos.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] se o SQLite não abrir ou os PRAGMAs falharem.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| StoreError::Backend(format!("abrir :memory:: {e}")))?;
        Self::finish(conn)
    }

    fn finish(conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)
            .map_err(|e| StoreError::Backend(format!("busy_timeout: {e}")))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| StoreError::Backend(format!("synchronous=NORMAL: {e}")))?;
        conn.execute_batch(DDL)
            .map_err(|e| StoreError::Backend(format!("criar fsm_events: {e}")))?;
        let current: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| StoreError::Backend(format!("ler user_version: {e}")))?;
        if current < SCHEMA_VERSION {
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(|e| StoreError::Backend(format!("gravar user_version: {e}")))?;
        }
        Ok(Self { conn })
    }

    /// Execuções presentes no log, em ordem alfabética.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite.
    pub fn list_runs(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT run FROM fsm_events ORDER BY run")
            .map_err(backend)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(backend)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(backend)
    }

    /// Quantidade de eventos do `run` (0 se desconhecido).
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite.
    pub fn event_count(&self, run: &str) -> Result<u64, StoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM fsm_events WHERE run = ?1",
                [run],
                |row| row.get(0),
            )
            .map_err(backend)?;
        seq_from_i64(count)
    }
}

impl EventStore for SqliteEventStore {
    fn append(&mut self, run: &str, event: &serde_json::Value) -> Result<Seq, StoreError> {
        let payload = serde_json::to_string(event)?;
        // IMMEDIATE pega o lock de escrita já no BEGIN: `max(seq) + 1` e o INSERT ficam
        // indivisíveis para as outras conexões (sem corrida entre dois appends do mesmo run).
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        let next: i64 = tx
            .query_row(SELECT_NEXT_SEQ, [run], |row| row.get(0))
            .map_err(backend)?;
        let seq = seq_from_i64(next)?;
        tx.execute(
            "INSERT INTO fsm_events (run, seq, event) VALUES (?1, ?2, ?3)",
            params![run, next, payload],
        )
        .map_err(backend)?;
        tx.commit().map_err(backend)?;
        Ok(seq)
    }

    fn load(&self, run: &str) -> Result<Vec<(Seq, serde_json::Value)>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT seq, event FROM fsm_events WHERE run = ?1 ORDER BY seq")
            .map_err(backend)?;
        let rows = stmt
            .query_map([run], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(backend)?;
        let mut log = Vec::new();
        for row in rows {
            let (seq, raw) = row.map_err(backend)?;
            // JSON inválido no banco é corrupção do log, não falha de backend → Codec.
            log.push((seq_from_i64(seq)?, serde_json::from_str(&raw)?));
        }
        Ok(log)
    }
}

/// Erro do `rusqlite` como [`StoreError::Backend`], com o texto original preservado.
fn backend(err: rusqlite::Error) -> StoreError {
    StoreError::Backend(err.to_string())
}

/// Converte `seq`/contagem vinda do SQLite (`INTEGER` = `i64`) para [`Seq`].
fn seq_from_i64(value: i64) -> Result<Seq, StoreError> {
    u64::try_from(value)
        .map_err(|_| StoreError::Backend(format!("valor negativo onde se esperava seq: {value}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pragma<T: rusqlite::types::FromSql>(conn: &Connection, name: &str) -> T {
        conn.pragma_query_value(None, name, |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn file_db_uses_wal_normal_and_schema_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteEventStore::open(dir.path().join("sub/events.db")).unwrap();
        assert_eq!(pragma::<String>(&store.conn, "journal_mode"), "wal");
        assert_eq!(pragma::<i64>(&store.conn, "synchronous"), 1, "NORMAL");
        assert_eq!(pragma::<i64>(&store.conn, "busy_timeout"), 5000);
        assert_eq!(pragma::<i64>(&store.conn, "user_version"), SCHEMA_VERSION);
    }

    #[test]
    fn in_memory_db_has_schema_and_pragmas() {
        let store = SqliteEventStore::open_in_memory().unwrap();
        assert_eq!(pragma::<i64>(&store.conn, "synchronous"), 1, "NORMAL");
        assert_eq!(pragma::<i64>(&store.conn, "user_version"), SCHEMA_VERSION);
        let sql: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'fsm_events'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(sql.contains("WITHOUT ROWID"), "{sql}");
        assert!(sql.contains("PRIMARY KEY (run, seq)"), "{sql}");
    }

    #[test]
    fn append_numbers_from_one_and_load_is_ordered() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();
        assert_eq!(store.append("r", &serde_json::json!({"n": 1})).unwrap(), 1);
        assert_eq!(store.append("r", &serde_json::json!({"n": 2})).unwrap(), 2);
        let log = store.load("r").unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].0, 1);
        assert_eq!(log[1].1, serde_json::json!({"n": 2}));
        assert_eq!(store.event_count("r").unwrap(), 2);
        assert_eq!(store.list_runs().unwrap(), ["r"]);
    }

    #[test]
    fn unknown_run_is_empty() {
        let store = SqliteEventStore::open_in_memory().unwrap();
        assert!(store.load("nada").unwrap().is_empty());
        assert_eq!(store.event_count("nada").unwrap(), 0);
        assert!(store.list_runs().unwrap().is_empty());
    }
}
