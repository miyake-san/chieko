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
//! - **Esquema versionado**: `PRAGMA user_version` controla a versão do esquema (v1 → v2 com
//!   tabela aditiva `fsm_snapshots`). Fail-closed: recusa abrir se `user_version > SCHEMA_VERSION`.
//! - **Snapshots & compactação** (opt-in): `save_snapshot`, `load_snapshot`, `compact_upto_seq`
//!   preservam `seq` estritamente crescente — `append` posterior nunca reutiliza `seq` compactados.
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

use chrono::Utc;
use kit_fsm::{EventStore, Seq, StoreError};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;

/// Versão de esquema gravada em `PRAGMA user_version`.
/// v1: esquema original (`fsm_events`).
/// v2: adiciona tabela `fsm_snapshots` para snapshots e compactação.
pub const SCHEMA_VERSION: i64 = 2;

/// Espera máxima por um lock de escrita (5 s, igual a `chieko-store`).
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// DDL do esquema v1 (eventos).
const DDL_V1: &str = "
CREATE TABLE IF NOT EXISTS fsm_events (
  run   TEXT    NOT NULL,
  seq   INTEGER NOT NULL,
  event TEXT    NOT NULL,
  PRIMARY KEY (run, seq)
) WITHOUT ROWID;
";

/// DDL aditivo v2 (snapshots para compactação).
const DDL_V2: &str = "
CREATE TABLE IF NOT EXISTS fsm_snapshots (
  run       TEXT    PRIMARY KEY,
  upto_seq  INTEGER NOT NULL,
  state     TEXT    NOT NULL,
  created_at TEXT   NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_fsm_snapshots_upto_seq ON fsm_snapshots(upto_seq);
";

/// Próxima posição livre do `run` (1 quando o log e os snapshots estão vazios).
/// Considera tanto `fsm_events` quanto `fsm_snapshots` para nunca reutilizar sequências já
/// compactadas mesmo quando todos os eventos do `run` foram removidos.
const SELECT_NEXT_SEQ: &str = "
SELECT MAX(
  COALESCE((SELECT MAX(seq) FROM fsm_events WHERE run = ?1), 0),
  COALESCE((SELECT upto_seq FROM fsm_snapshots WHERE run = ?1), 0)
) + 1
";

/// Snapshot salvo para um `run` (estado serializado + metadados).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    /// Número do último evento incluído no snapshot.
    pub upto_seq: u64,
    /// Estado serializado (JSON) do reducer no momento do snapshot.
    pub state: serde_json::Value,
    /// Timestamp ISO 8601 da criação do snapshot.
    pub created_at: String,
}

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
    /// [`StoreError::Backend`] se o SQLite não abrir, os PRAGMAs falharem, ou se
    /// `PRAGMA user_version > SCHEMA_VERSION` (fail-closed contra downgrade de binário).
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

    fn finish(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)
            .map_err(|e| StoreError::Backend(format!("busy_timeout: {e}")))?;

        // Fail-closed ANTES de qualquer DDL ou mutação de esquema: recusa abrir se o banco foi
        // criado por uma versão futura.
        let current: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| StoreError::Backend(format!("ler user_version: {e}")))?;
        if current > SCHEMA_VERSION {
            return Err(StoreError::Backend(format!(
                "banco de dados tem user_version {} > SCHEMA_VERSION {} — recusa abrir (fail-closed)",
                current, SCHEMA_VERSION
            )));
        }

        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| StoreError::Backend(format!("synchronous=NORMAL: {e}")))?;

        if current < SCHEMA_VERSION {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| StoreError::Backend(format!("iniciar migração: {e}")))?;
            tx.execute_batch(DDL_V1)
                .map_err(|e| StoreError::Backend(format!("criar fsm_events: {e}")))?;
            tx.execute_batch(DDL_V2)
                .map_err(|e| StoreError::Backend(format!("criar fsm_snapshots: {e}")))?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(|e| StoreError::Backend(format!("gravar user_version: {e}")))?;
            tx.commit()
                .map_err(|e| StoreError::Backend(format!("confirmar migração: {e}")))?;
        }
        Ok(Self { conn })
    }

    /// Execuções presentes no log (ou preservadas apenas em snapshot), em ordem alfabética.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite.
    pub fn list_runs(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT run FROM fsm_events UNION SELECT run FROM fsm_snapshots ORDER BY run")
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

    /// Salva um snapshot do estado atual do `run` (até `upto_seq`).
    ///
    /// O snapshot inclui o `state` serializado e o `upto_seq` máximo. Uso opt-in para compactação.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite ou serialização JSON.
    pub fn save_snapshot(&self, run: &str, upto_seq: u64, state: &Value) -> Result<(), StoreError> {
        let upto_seq_i64 = seq_to_i64(upto_seq)?;
        let payload = serde_json::to_string(state)?;
        let created_at = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO fsm_snapshots (run, upto_seq, state, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(run) DO UPDATE SET
                   upto_seq = excluded.upto_seq,
                   state = excluded.state,
                   created_at = excluded.created_at",
                params![run, upto_seq_i64, payload, created_at],
            )
            .map_err(backend)?;
        Ok(())
    }

    /// Carrega o snapshot mais recente do `run` (se existir).
    ///
    /// Retorna `None` se não houver snapshot para este `run`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite ou desserialização JSON.
    pub fn load_snapshot(&self, run: &str) -> Result<Option<Snapshot>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT upto_seq, state, created_at FROM fsm_snapshots WHERE run = ?1")
            .map_err(backend)?;

        let row = stmt
            .query_row([run], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()
            .map_err(backend)?;
        let Some((raw_seq, raw_state, created_at)) = row else {
            return Ok(None);
        };
        Ok(Some(Snapshot {
            upto_seq: seq_from_i64(raw_seq)?,
            state: serde_json::from_str(&raw_state)?,
            created_at,
        }))
    }

    /// Compacta eventos do `run` até `upto_seq` (inclusive).
    ///
    /// Remove eventos `seq <= upto_seq` da tabela `fsm_events` e atualiza o snapshot quando
    /// `upto_seq` for igual ao snapshot existente (nunca reduz `upto_seq` de um snapshot mais
    /// recente). A validação e a remoção rodam juntas em `BEGIN IMMEDIATE` para garantir
    /// atomicidade. `append` consulta tanto `fsm_events` quanto `fsm_snapshots`, então sequências
    /// compactadas nunca são reutilizadas mesmo se todos os eventos forem removidos.
    ///
    /// Requer que já exista um snapshot para o `run` com `snap.upto_seq >= upto_seq`. Retorna o
    /// número de eventos removidos.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] em falha do SQLite; [`StoreError::Codec`] se serialização falhar.
    pub fn compact_upto_seq(
        &mut self,
        run: &str,
        upto_seq: u64,
        state: &Value,
    ) -> Result<u64, StoreError> {
        let upto_seq_i64 = seq_to_i64(upto_seq)?;
        let payload = serde_json::to_string(state)?;
        let created_at = Utc::now().to_rfc3339();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;

        let existing_seq: Option<i64> = tx
            .query_row(
                "SELECT upto_seq FROM fsm_snapshots WHERE run = ?1",
                [run],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let Some(existing_seq) = existing_seq else {
            return Err(StoreError::Backend(
                "não existe snapshot para este run — salve um snapshot primeiro".into(),
            ));
        };
        let existing_u64 = seq_from_i64(existing_seq)?;
        if existing_u64 < upto_seq {
            return Err(StoreError::Backend(format!(
                "snapshot existente upto_seq={} < solicitado {} — não pode compactar sem perder estado",
                existing_u64, upto_seq
            )));
        }

        let removed = tx
            .execute(
                "DELETE FROM fsm_events WHERE run = ?1 AND seq <= ?2",
                params![run, upto_seq_i64],
            )
            .map_err(backend)?;

        // Só atualiza o registro do snapshot se o novo upto_seq não reduzir o existente.
        if existing_u64 == upto_seq {
            tx.execute(
                "UPDATE fsm_snapshots SET state = ?2, created_at = ?3 WHERE run = ?1",
                params![run, payload, created_at],
            )
            .map_err(backend)?;
        }

        tx.commit().map_err(backend)?;
        Ok(removed as u64)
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

/// Converte [`Seq`] para `i64` sem overflow silencioso.
fn seq_to_i64(value: Seq) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::Backend(format!("seq excede i64::MAX: {value}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;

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

        // Verifica tabela v2
        let sql2: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'fsm_snapshots'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(sql2.contains("PRIMARY KEY"), "{sql2}");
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

    // --- Testes v2: snapshots e compactação ---

    #[test]
    fn save_and_load_snapshot() {
        let store = SqliteEventStore::open_in_memory().unwrap();
        let state = serde_json::json!({"phase": "Done", "counter": 42});
        store.save_snapshot("run-1", 10, &state).unwrap();

        let snap = store.load_snapshot("run-1").unwrap().unwrap();
        assert_eq!(snap.upto_seq, 10);
        assert_eq!(snap.state, state);
    }

    #[test]
    fn compact_upto_seq_preserves_seq_monotonic() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();

        // Adiciona 20 eventos
        for i in 1..=20 {
            store.append("run-1", &serde_json::json!({"n": i})).unwrap();
        }
        assert_eq!(store.event_count("run-1").unwrap(), 20);

        // Snapshot no 10
        let state_at_10 = serde_json::json!({"last_n": 10});
        store.save_snapshot("run-1", 10, &state_at_10).unwrap();

        // Compacta até 10
        let removed = store.compact_upto_seq("run-1", 10, &state_at_10).unwrap();
        assert_eq!(removed, 10);
        assert_eq!(store.event_count("run-1").unwrap(), 10); // sobram 11-20

        // Próximo append deve ser seq=21 (nunca reutiliza 1-10)
        let next_seq = store
            .append("run-1", &serde_json::json!({"n": 21}))
            .unwrap();
        assert_eq!(next_seq, 21);

        // Verifica que eventos 1-10 foram removidos e 11-21 existem
        let log = store.load("run-1").unwrap();
        assert_eq!(log.len(), 11); // 11-21
        assert_eq!(log[0].0, 11);
        assert_eq!(log[10].0, 21);
    }

    #[test]
    fn compact_requires_snapshot_with_sufficient_upto_seq() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();

        // Adiciona eventos
        for i in 1..=20 {
            store.append("run-1", &serde_json::json!({"n": i})).unwrap();
        }

        // Snapshot só até 5
        store
            .save_snapshot("run-1", 5, &serde_json::json!({"last": 5}))
            .unwrap();

        // Tentar compactar até 10 deve falhar (snapshot só até 5)
        let err = store
            .compact_upto_seq("run-1", 10, &serde_json::json!({"last": 10}))
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("snapshot existente upto_seq=5 < solicitado 10")
        );

        // Compactar até 5 deve funcionar
        let removed = store
            .compact_upto_seq("run-1", 5, &serde_json::json!({"last": 5}))
            .unwrap();
        assert_eq!(removed, 5);
    }

    #[test]
    fn compact_without_snapshot_fails() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();
        store.append("run-1", &serde_json::json!({"n": 1})).unwrap();

        let err = store
            .compact_upto_seq("run-1", 1, &serde_json::json!({}))
            .unwrap_err();
        assert!(err.to_string().contains("não existe snapshot"));
    }

    #[test]
    fn migration_v1_to_v2_preserves_existing_events() {
        // Cria banco v1
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(DDL_V1).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO fsm_events (run, seq, event) VALUES ('run-a', 1, '{\"n\":1}')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO fsm_events (run, seq, event) VALUES ('run-a', 2, '{\"n\":2}')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO fsm_events (run, seq, event) VALUES ('run-b', 1, '{\"n\":10}')",
                [],
            )
            .unwrap();
        }

        // Abre com v2 — deve migrar automaticamente
        let store = SqliteEventStore::open(&path).unwrap();
        assert_eq!(pragma::<i64>(&store.conn, "user_version"), SCHEMA_VERSION);

        // Dados originais preservados
        let log_a = store.load("run-a").unwrap();
        assert_eq!(log_a.len(), 2);
        assert_eq!(log_a[0].1, serde_json::json!({"n": 1}));
        assert_eq!(log_a[1].1, serde_json::json!({"n": 2}));

        let log_b = store.load("run-b").unwrap();
        assert_eq!(log_b.len(), 1);
        assert_eq!(log_b[0].1, serde_json::json!({"n": 10}));

        // Tabela v2 criada
        let tables: Vec<String> = store
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(tables.contains(&"fsm_snapshots".to_string()));
    }

    #[test]
    fn reject_downgrade_fail_closed() {
        // Cria banco com versão futura
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(DDL_V1).unwrap();
            conn.execute_batch(DDL_V2).unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }

        // Tentar abrir deve falhar (fail-closed)
        let err = SqliteEventStore::open(&path).unwrap_err();
        assert!(err.to_string().contains("recusa abrir (fail-closed)"));
        assert!(err.to_string().contains(&(SCHEMA_VERSION + 1).to_string()));
    }

    // --- Testes de concorrência ---

    #[test]
    fn concurrent_appends_same_run_no_duplicate_seq() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("concurrent.db");
        SqliteEventStore::open(&path).unwrap(); // inicializa

        const THREADS: usize = 8;
        const APPENDS_PER_THREAD: usize = 50;
        let barrier = Arc::new(Barrier::new(THREADS));
        let path_clone = path.clone();

        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                let path = path_clone.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    let mut store = SqliteEventStore::open(&path).unwrap();
                    barrier.wait();
                    for i in 0..APPENDS_PER_THREAD {
                        let _ = store.append("concurrent-run", &serde_json::json!({"thread": i}));
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        // Verifica: 8*50 = 400 eventos, seqs 1..400 sem duplicatas
        let store = SqliteEventStore::open(&path).unwrap();
        let log = store.load("concurrent-run").unwrap();
        assert_eq!(log.len(), THREADS * APPENDS_PER_THREAD);
        let seqs: Vec<u64> = log.iter().map(|(s, _)| *s).collect();
        let mut sorted = seqs.clone();
        sorted.sort_unstable();
        assert_eq!(
            seqs, sorted,
            "seqs devem ser estritamente crescentes sem duplicatas"
        );
        assert_eq!(sorted[0], 1);
        assert_eq!(
            sorted[sorted.len() - 1],
            (THREADS * APPENDS_PER_THREAD) as u64
        );
    }

    #[test]
    fn concurrent_compact_and_append_same_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("compact_concurrent.db");

        // Popula inicial
        {
            let mut store = SqliteEventStore::open(&path).unwrap();
            for i in 1..=100 {
                store.append("run-1", &serde_json::json!({"n": i})).unwrap();
            }
            store
                .save_snapshot("run-1", 50, &serde_json::json!({"at": 50}))
                .unwrap();
        }

        let barrier = Arc::new(Barrier::new(2));
        let path_clone = path.clone();

        // Thread 1: compacta
        let h1 = {
            let path = path_clone.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let mut store = SqliteEventStore::open(&path).unwrap();
                barrier.wait();
                let _ = store.compact_upto_seq("run-1", 50, &serde_json::json!({"at": 50}));
            })
        };

        // Thread 2: faz append
        let h2 = {
            let path = path_clone.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let mut store = SqliteEventStore::open(&path).unwrap();
                barrier.wait();
                for i in 101..=150 {
                    let _ = store.append("run-1", &serde_json::json!({"n": i}));
                }
            })
        };

        h1.join().unwrap();
        h2.join().unwrap();

        // Verifica integridade
        let store = SqliteEventStore::open(&path).unwrap();
        let log = store.load("run-1").unwrap();

        // Deve ter eventos 51-100 (compactados 1-50) + 101-150 (append concorrente)
        // Total = 50 + 50 = 100
        assert_eq!(log.len(), 100);

        // Verifica monotonicidade
        let seqs: Vec<u64> = log.iter().map(|(s, _)| *s).collect();
        let mut sorted = seqs.clone();
        sorted.sort_unstable();
        assert_eq!(seqs, sorted, "seqs devem ser estritamente crescentes");

        // Primeiro deve ser 51, último 150
        assert_eq!(sorted[0], 51);
        assert_eq!(sorted[sorted.len() - 1], 150);
    }

    #[test]
    fn compact_all_events_preserves_monotonic_seq_and_list_runs() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();
        for i in 1..=10 {
            let seq = store
                .append("run-full", &serde_json::json!({"n": i}))
                .unwrap();
            assert_eq!(seq, i);
        }
        store
            .save_snapshot("run-full", 10, &serde_json::json!({"step": 10}))
            .unwrap();
        let removed = store
            .compact_upto_seq("run-full", 10, &serde_json::json!({"step": 10}))
            .unwrap();
        assert_eq!(removed, 10);
        assert_eq!(store.event_count("run-full").unwrap(), 0);
        assert_eq!(store.list_runs().unwrap(), vec!["run-full"]);

        let next = store
            .append("run-full", &serde_json::json!({"n": 11}))
            .unwrap();
        assert_eq!(next, 11, "nunca deve reutilizar seq após compactar tudo");
    }

    #[test]
    fn reject_downgrade_fail_closed_does_not_mutate_future_schema() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("future.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let err = SqliteEventStore::open(&db_path).unwrap_err();
        assert!(err.to_string().contains("fail-closed"));

        let conn = Connection::open(&db_path).unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'fsm_snapshots'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            tables, 0,
            "fail-closed não deve criar tabelas no banco futuro"
        );
    }

    #[test]
    fn compact_does_not_shrink_existing_higher_snapshot() {
        let mut store = SqliteEventStore::open_in_memory().unwrap();
        for i in 1..=20 {
            store
                .append("run-hi", &serde_json::json!({"n": i}))
                .unwrap();
        }
        store
            .save_snapshot("run-hi", 20, &serde_json::json!({"step": 20}))
            .unwrap();
        let removed = store
            .compact_upto_seq("run-hi", 10, &serde_json::json!({"step": 10}))
            .unwrap();
        assert_eq!(removed, 10);
        let snap = store.load_snapshot("run-hi").unwrap().unwrap();
        assert_eq!(snap.upto_seq, 20);
        assert_eq!(snap.state, serde_json::json!({"step": 20}));
    }
}
