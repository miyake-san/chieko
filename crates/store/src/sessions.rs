//! Sessões de pesquisa em `research_sessions` (handoff 05 §2).
//!
//! Toda mutação é **uma transação `BEGIN IMMEDIATE`** (RE-1): duas chamadas concorrentes — de
//! threads ou de processos — nunca perdem atualização. O relógio é injetado (`now`).

use std::sync::Arc;

use chieko_core::{
    ResearchSession, ResearchSessionStatus, Source, Tag,
    time::{format_ts, parse_ts},
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::{
    db::Db,
    error::{Result, StoreError},
};

/// Repositório de sessões.
#[derive(Debug, Clone)]
pub struct SessionRepo {
    db: Arc<Db>,
}

impl SessionRepo {
    /// Usa o banco compartilhado.
    #[must_use]
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    /// Insere ou substitui a sessão inteira (equivale ao `_save` do Python).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn save(&self, session: &ResearchSession) -> Result<()> {
        self.db.with(|conn| save_in(conn, session))
    }

    /// Lê uma sessão.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou JSON corrompido.
    pub fn get(&self, id: Uuid) -> Result<Option<ResearchSession>> {
        self.db.with(|conn| load_in(conn, id))
    }

    /// Lista, mais recentes primeiro, com filtro opcional de status. Linhas com status
    /// desconhecido são lidas como `archived` (RE-4) — a lista nunca falha por isso.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou JSON corrompido.
    pub fn list(&self, status: Option<ResearchSessionStatus>) -> Result<Vec<ResearchSession>> {
        self.db.with(|conn| {
            let ids: Vec<String> = {
                let mut stmt = conn.prepare(
                    "SELECT id FROM research_sessions
                     WHERE (?1 IS NULL OR status = ?1) ORDER BY updated_at DESC, id",
                )?;
                let rows =
                    stmt.query_map([status.map(ResearchSessionStatus::as_str)], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            ids.iter()
                .filter_map(|raw| Uuid::parse_str(raw).ok())
                .filter_map(|id| load_in(conn, id).transpose())
                .collect()
        })
    }

    /// Remove a sessão. `true` se existia.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn delete(&self, id: Uuid) -> Result<bool> {
        self.db.with(|conn| {
            Ok(conn.execute(
                "DELETE FROM research_sessions WHERE id = ?1",
                [id.to_string()],
            )? > 0)
        })
    }

    /// Acrescenta uma fonte (atômico).
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] se a sessão não existe.
    pub fn add_source(
        &self,
        id: Uuid,
        source: Source,
        now: DateTime<Utc>,
    ) -> Result<ResearchSession> {
        self.mutate(id, now, |s| s.sources.push(source))
    }

    /// Acrescenta uma nota com cabeçalho `## <timestamp>` (atômico), igual ao Python.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] se a sessão não existe.
    pub fn add_note(&self, id: Uuid, note: &str, now: DateTime<Utc>) -> Result<ResearchSession> {
        self.mutate(id, now, |s| {
            s.notes
                .push_str(&format!("\n\n## {}\n{note}", format_ts(now)));
        })
    }

    /// Muda o status (atômico).
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] se a sessão não existe.
    pub fn set_status(
        &self,
        id: Uuid,
        status: ResearchSessionStatus,
        now: DateTime<Utc>,
    ) -> Result<ResearchSession> {
        self.mutate(id, now, |s| s.status = status)
    }

    /// Marca como concluída.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] se a sessão não existe.
    pub fn complete(&self, id: Uuid, now: DateTime<Utc>) -> Result<ResearchSession> {
        self.set_status(id, ResearchSessionStatus::Completed, now)
    }

    fn mutate(
        &self,
        id: Uuid,
        now: DateTime<Utc>,
        change: impl FnOnce(&mut ResearchSession),
    ) -> Result<ResearchSession> {
        self.db.with(|conn| {
            // IMMEDIATE: pega o lock de escrita já no BEGIN, então ler-modificar-gravar é atômico.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut session = load_in(&tx, id)?.ok_or(StoreError::NotFound {
                kind: "session",
                id,
            })?;
            change(&mut session);
            session.updated_at = now;
            save_in(&tx, &session)?;
            tx.commit()?;
            Ok(session)
        })
    }
}

fn save_in(conn: &Connection, s: &ResearchSession) -> Result<()> {
    conn.execute(
        "INSERT INTO research_sessions
           (id, title, description, status, notes, tags_json, sources_json,
            knowledge_item_ids_json, metadata_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
           title = excluded.title, description = excluded.description, status = excluded.status,
           notes = excluded.notes, tags_json = excluded.tags_json, sources_json = excluded.sources_json,
           knowledge_item_ids_json = excluded.knowledge_item_ids_json,
           metadata_json = excluded.metadata_json, updated_at = excluded.updated_at",
        params![
            s.id.to_string(), s.title, s.description, s.status.as_str(), s.notes,
            encode("tags_json", &s.tags)?, encode("sources_json", &s.sources)?,
            encode("knowledge_item_ids_json", &s.knowledge_items)?, encode("metadata_json", &s.metadata)?,
            format_ts(s.created_at), format_ts(s.updated_at),
        ],
    )?;
    Ok(())
}

fn load_in(conn: &Connection, id: Uuid) -> Result<Option<ResearchSession>> {
    type Row = (
        String,
        Option<String>,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
    );
    let row: Option<Row> = conn
        .query_row(
            "SELECT title, description, status, notes, tags_json, sources_json,
                    knowledge_item_ids_json, metadata_json, created_at, updated_at
             FROM research_sessions WHERE id = ?1",
            [id.to_string()],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )
        .optional()?;
    let Some((title, description, status, notes, tags, sources, items, metadata, created, updated)) =
        row
    else {
        return Ok(None);
    };
    let status = ResearchSessionStatus::parse(&status).unwrap_or_else(|| {
        tracing::warn!(%id, status, "status desconhecido; lido como archived");
        ResearchSessionStatus::Archived
    });
    let when = |raw: &str| {
        parse_ts(raw).unwrap_or_else(|| {
            tracing::warn!(%id, raw, "data ilegível; usando agora");
            Utc::now()
        })
    };
    Ok(Some(ResearchSession {
        id,
        title,
        description,
        status,
        notes,
        tags: decode::<Vec<Tag>>("tags_json", &tags)?,
        sources: decode::<Vec<Source>>("sources_json", &sources)?,
        knowledge_items: decode::<Vec<Uuid>>("knowledge_item_ids_json", &items)?,
        metadata: decode("metadata_json", &metadata)?,
        created_at: when(&created),
        updated_at: when(&updated),
    }))
}

fn decode<T: DeserializeOwned>(column: &'static str, raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|source| StoreError::Json { column, source })
}

fn encode<T: serde::Serialize>(column: &'static str, value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|source| StoreError::Json { column, source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn repo() -> SessionRepo {
        SessionRepo::new(Arc::new(Db::open_in_memory().unwrap()))
    }

    fn t(sec: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, sec).unwrap()
    }

    #[test]
    fn create_get_list_delete() {
        let r = repo();
        let mut a = ResearchSession::new("A");
        a.description = Some("desc".into());
        a.tags = vec![Tag::new("x")];
        let b = ResearchSession::new("B");
        r.save(&a).unwrap();
        r.save(&b).unwrap();

        let got = r.get(a.id).unwrap().unwrap();
        assert_eq!(
            (got.title.as_str(), got.description.as_deref()),
            ("A", Some("desc"))
        );
        assert_eq!(got.tags, a.tags);
        assert_eq!(r.list(None).unwrap().len(), 2);
        assert!(r.delete(a.id).unwrap());
        assert!(r.get(a.id).unwrap().is_none());
        assert!(!r.delete(a.id).unwrap());
    }

    #[test]
    fn add_note_source_and_complete() {
        let r = repo();
        let s = ResearchSession::new("S");
        r.save(&s).unwrap();

        let s2 = r.add_note(s.id, "primeira", t(1)).unwrap();
        assert_eq!(s2.notes, "\n\n## 2025-01-01T00:00:01+00:00\nprimeira");
        r.add_source(s.id, Source::new("fonte"), t(2)).unwrap();
        let done = r.complete(s.id, t(3)).unwrap();
        assert_eq!(done.status, ResearchSessionStatus::Completed);
        assert_eq!(done.updated_at, t(3));

        let back = r.get(s.id).unwrap().unwrap();
        assert_eq!(
            (back.sources.len(), back.status),
            (1, ResearchSessionStatus::Completed)
        );
        assert_eq!(
            r.list(Some(ResearchSessionStatus::Completed))
                .unwrap()
                .len(),
            1
        );
        assert!(
            r.list(Some(ResearchSessionStatus::Active))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn mutating_a_missing_session_is_not_found_not_an_upsert() {
        let r = repo();
        let id = Uuid::new_v4();
        assert!(matches!(
            r.add_note(id, "x", t(0)),
            Err(StoreError::NotFound { .. })
        ));
        assert!(r.get(id).unwrap().is_none(), "RE-5: nada foi criado");
    }

    #[test]
    fn unknown_status_is_read_as_archived_re4() {
        let r = repo();
        let s = ResearchSession::new("S");
        r.save(&s).unwrap();
        r.db.with(|c| Ok(c.execute("UPDATE research_sessions SET status = 'weird'", [])?))
            .unwrap();
        assert_eq!(
            r.list(None).unwrap()[0].status,
            ResearchSessionStatus::Archived
        );
    }

    #[test]
    fn concurrent_writers_on_separate_connections_lose_no_updates_re1() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chieko.db");
        let seed = ResearchSession::new("concorrência");
        SessionRepo::new(Arc::new(Db::open(&path).unwrap()))
            .save(&seed)
            .unwrap();

        // Conexões distintas = situação real "2 servidores MCP + CLI no mesmo arquivo".
        let handles: Vec<_> = (0..4)
            .map(|w| {
                let path = path.clone();
                let id = seed.id;
                std::thread::spawn(move || {
                    let repo = SessionRepo::new(Arc::new(Db::open(&path).unwrap()));
                    for n in 0..10 {
                        repo.add_note(id, &format!("w{w}-n{n}"), Utc::now())
                            .unwrap();
                        repo.add_source(id, Source::new(format!("s{w}-{n}")), Utc::now())
                            .unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        let s = SessionRepo::new(Arc::new(Db::open(&path).unwrap()))
            .get(seed.id)
            .unwrap()
            .unwrap();
        assert_eq!(s.sources.len(), 40, "nenhuma fonte perdida");
        assert_eq!(s.notes.matches("## ").count(), 40, "nenhuma nota perdida");
    }
}
