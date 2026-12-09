//! DDL **literal** do `chieko.db` (handoff 03 §3 e 05 §2.1) e migração.
//!
//! O banco é compartilhado com o Python durante a migração (strangler): regras inegociáveis
//! — nenhuma coluna removida/renomeada, nada além de DDL **aditivo**, tudo `IF NOT EXISTS`.
//! `PRAGMA user_version` (KB-11) é a única adição: 0 = criado pelo Python, 1 = visto pelo Rust.

use rusqlite::Connection;

use crate::error::Result;

/// Versão de esquema escrita por este crate.
pub const SCHEMA_VERSION: i64 = 1;

/// DDL idêntico ao do Python (+ `research_sessions`, antes criada por outro pacote — ADR-002
/// §Migration 3 pede um módulo único).
pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS knowledge_items (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, summary TEXT, content TEXT NOT NULL,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
  tags_json TEXT NOT NULL DEFAULT '[]', sources_json TEXT NOT NULL DEFAULT '[]',
  metadata_json TEXT NOT NULL DEFAULT '{}');
CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts
  USING fts5(id UNINDEXED, title, content, summary);
CREATE TABLE IF NOT EXISTS tags (name TEXT PRIMARY KEY, color TEXT, description TEXT);
CREATE TABLE IF NOT EXISTS item_tags (
  item_id TEXT NOT NULL, tag_name TEXT NOT NULL, PRIMARY KEY (item_id, tag_name));
CREATE TABLE IF NOT EXISTS graph_entities (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, entity_type TEXT NOT NULL, description TEXT,
  properties_json TEXT NOT NULL DEFAULT '{}', source_ids_json TEXT NOT NULL DEFAULT '[]');
CREATE TABLE IF NOT EXISTS graph_edges (
  id TEXT PRIMARY KEY, source_id TEXT NOT NULL, target_id TEXT NOT NULL,
  relationship_type TEXT NOT NULL, weight REAL NOT NULL DEFAULT 1.0,
  properties_json TEXT NOT NULL DEFAULT '{}', evidence TEXT);
CREATE INDEX IF NOT EXISTS idx_graph_edges_source ON graph_edges(source_id);
CREATE INDEX IF NOT EXISTS idx_graph_edges_target ON graph_edges(target_id);
CREATE TABLE IF NOT EXISTS research_sessions (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, description TEXT,
  status TEXT NOT NULL DEFAULT 'active', notes TEXT NOT NULL DEFAULT '',
  tags_json TEXT NOT NULL DEFAULT '[]', sources_json TEXT NOT NULL DEFAULT '[]',
  knowledge_item_ids_json TEXT NOT NULL DEFAULT '[]', metadata_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
";

/// Cria o esquema (idempotente) e marca `user_version`. Chamar **uma vez** na abertura.
///
/// # Errors
///
/// Erros do SQLite.
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(DDL)?;
    let current: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current < SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_every_object_and_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();

        let mut names: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' AND name NOT LIKE 'knowledge_fts_%' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        names.sort();
        assert_eq!(
            names,
            [
                "graph_edges",
                "graph_entities",
                "idx_graph_edges_source",
                "idx_graph_edges_target",
                "item_tags",
                "knowledge_fts",
                "knowledge_items",
                "research_sessions",
                "tags",
            ]
        );
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn fts5_is_available_in_the_bundled_sqlite() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO knowledge_fts(id, title, content, summary) VALUES ('1','Rust','corpo','')",
            [],
        )
        .unwrap();
        let hit: String = conn
            .query_row(
                "SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH 'rust'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hit, "1");
    }
}
