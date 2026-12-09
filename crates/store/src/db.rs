//! Conexão SQLite compartilhada e operações sobre o índice (itens, FTS, tags).
//!
//! Uma conexão por processo, em **WAL** com `busy_timeout` e `foreign_keys` (KB-9). O SQLite é
//! síncrono; servidores `async` devem chamar o store dentro de `spawn_blocking` (D-core-1).

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use chieko_core::{KnowledgeItem, Tag, time::format_ts};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::{
    error::{Result, StoreError},
    fts::{SearchMode, match_expression},
    schema,
};

/// Handle do banco. `Send + Sync` (a conexão fica atrás de um `Mutex`).
#[derive(Debug)]
pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    /// Abre (criando) o arquivo, ativa WAL/`busy_timeout`/`foreign_keys` e migra o esquema.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de criação do diretório pai.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        Self::finish(conn)
    }

    /// Banco em memória (testes).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn open_in_memory() -> Result<Self> {
        Self::finish(Connection::open_in_memory()?)
    }

    fn finish(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        schema::migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Executa `f` com a conexão. Se uma thread entrou em pânico segurando o lock, a conexão do
    /// SQLite continua íntegra, então o envenenamento é ignorado.
    ///
    /// # Errors
    ///
    /// O que `f` devolver.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    /// Insere/atualiza um item: tabela, FTS e `item_tags` numa única transação.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de serialização JSON.
    pub fn upsert_item(&self, item: &KnowledgeItem) -> Result<()> {
        let id = item.id.to_string();
        let tags_json = json("tags_json", &item.tags)?;
        let sources_json = json("sources_json", &item.sources)?;
        let metadata_json = json("metadata_json", &item.frontmatter)?;
        self.with(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO knowledge_items
                   (id, title, summary, content, created_at, updated_at, tags_json, sources_json, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                   title = excluded.title, summary = excluded.summary, content = excluded.content,
                   updated_at = excluded.updated_at, tags_json = excluded.tags_json,
                   sources_json = excluded.sources_json, metadata_json = excluded.metadata_json",
                params![
                    id, item.title, item.summary, item.content,
                    format_ts(item.created_at), format_ts(item.updated_at),
                    tags_json, sources_json, metadata_json
                ],
            )?;
            tx.execute("DELETE FROM knowledge_fts WHERE id = ?1", [&id])?;
            tx.execute(
                "INSERT INTO knowledge_fts (id, title, content, summary) VALUES (?1, ?2, ?3, ?4)",
                params![id, item.title, item.content, item.summary],
            )?;
            tx.execute("DELETE FROM item_tags WHERE item_id = ?1", [&id])?;
            for name in item.tag_names() {
                tx.execute("INSERT OR IGNORE INTO item_tags (item_id, tag_name) VALUES (?1, ?2)", [&id, name])?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Remove o item do índice. `true` se existia em `knowledge_items`.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn delete_item(&self, id: Uuid) -> Result<bool> {
        let id = id.to_string();
        self.with(|conn| {
            let tx = conn.transaction()?;
            let removed = tx.execute("DELETE FROM knowledge_items WHERE id = ?1", [&id])?;
            tx.execute("DELETE FROM knowledge_fts WHERE id = ?1", [&id])?;
            tx.execute("DELETE FROM item_tags WHERE item_id = ?1", [&id])?;
            tx.commit()?;
            Ok(removed > 0)
        })
    }

    /// Busca FTS5, por relevância (`ORDER BY rank`, KB-2). Busca vazia → lista vazia.
    ///
    /// # Errors
    ///
    /// Erros do SQLite (em `SearchMode::Raw`, inclui sintaxe FTS inválida).
    pub fn search_ids(&self, query: &str, limit: usize, mode: SearchMode) -> Result<Vec<Uuid>> {
        let Some(expr) = match_expression(query, mode) else {
            return Ok(Vec::new());
        };
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH ?1 ORDER BY rank LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![expr, to_i64(limit)], |r| r.get::<_, String>(0))?;
            Ok(parse_ids(rows.collect::<rusqlite::Result<Vec<_>>>()?))
        })
    }

    /// Ids com a tag (comparação exata, sensível a maiúsculas).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn ids_with_tag(&self, tag: &str) -> Result<Vec<Uuid>> {
        self.with(|conn| {
            let mut stmt =
                conn.prepare("SELECT item_id FROM item_tags WHERE tag_name = ?1 ORDER BY item_id")?;
            let rows = stmt.query_map([tag], |r| r.get::<_, String>(0))?;
            Ok(parse_ids(rows.collect::<rusqlite::Result<Vec<_>>>()?))
        })
    }

    /// Página de ids, mais recentes primeiro (`updated_at DESC`; ordem lexicográfica do ISO).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn list_item_ids(&self, offset: usize, limit: usize) -> Result<Vec<Uuid>> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM knowledge_items ORDER BY updated_at DESC, id LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt.query_map(params![to_i64(limit), to_i64(offset)], |r| {
                r.get::<_, String>(0)
            })?;
            Ok(parse_ids(rows.collect::<rusqlite::Result<Vec<_>>>()?))
        })
    }

    /// Todos os ids indexados (usado pelo `reindex` para achar órfãos).
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn all_item_ids(&self) -> Result<Vec<Uuid>> {
        self.with(|conn| {
            let mut stmt = conn.prepare("SELECT id FROM knowledge_items")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            Ok(parse_ids(rows.collect::<rusqlite::Result<Vec<_>>>()?))
        })
    }

    /// Cria/atualiza a linha da tag em `tags`.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn upsert_tag(&self, tag: &Tag) -> Result<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT INTO tags (name, color, description) VALUES (?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET color = excluded.color, description = excluded.description",
                params![tag.name, tag.color, tag.description],
            )?;
            Ok(())
        })
    }

    /// Tags cadastradas **mais** as que só existem em itens (KB-8), por nome.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name, color, description FROM tags
                 UNION ALL
                 SELECT DISTINCT tag_name, NULL, NULL FROM item_tags
                   WHERE tag_name NOT IN (SELECT name FROM tags)
                 ORDER BY 1",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Tag {
                    name: r.get(0)?,
                    color: r.get(1)?,
                    description: r.get(2)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Linha da tag, se cadastrada.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn get_tag(&self, name: &str) -> Result<Option<Tag>> {
        self.with(|conn| {
            Ok(conn
                .query_row(
                    "SELECT name, color, description FROM tags WHERE name = ?1",
                    [name],
                    |r| {
                        Ok(Tag {
                            name: r.get(0)?,
                            color: r.get(1)?,
                            description: r.get(2)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Remove a tag de `tags` e `item_tags` **só no índice**. `true` se algo foi removido.
    /// (Quem quer manter o Markdown coerente usa `Vault::delete_tag` — KB-7.)
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn delete_tag_rows(&self, name: &str) -> Result<bool> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let links = tx.execute("DELETE FROM item_tags WHERE tag_name = ?1", [name])?;
            let rows = tx.execute("DELETE FROM tags WHERE name = ?1", [name])?;
            tx.commit()?;
            Ok(links + rows > 0)
        })
    }

    /// Reassocia `src → dst` em `item_tags` e apaga `src`, **só no índice**.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    pub fn merge_tag_rows(&self, src: &str, dst: &str) -> Result<()> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT OR IGNORE INTO item_tags (item_id, tag_name)
                 SELECT item_id, ?2 FROM item_tags WHERE tag_name = ?1",
                [src, dst],
            )?;
            tx.execute("DELETE FROM item_tags WHERE tag_name = ?1", [src])?;
            tx.execute("DELETE FROM tags WHERE name = ?1", [src])?;
            tx.commit()?;
            Ok(())
        })
    }
}

fn json<T: serde::Serialize>(column: &'static str, value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|source| StoreError::Json { column, source })
}

/// `usize` → `i64` saturando (limites de SQL).
fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Ignora (com `warn`) ids que não são UUID: o índice pode ter sido editado por outra ferramenta.
fn parse_ids(raw: Vec<String>) -> Vec<Uuid> {
    raw.into_iter()
        .filter_map(|s| match Uuid::parse_str(&s) {
            Ok(id) => Some(id),
            Err(_) => {
                tracing::warn!(id = %s, "id inválido no índice; ignorado");
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str, content: &str, tags: &[&str]) -> KnowledgeItem {
        let mut it = KnowledgeItem::new(title, content);
        it.tags = tags.iter().map(|t| Tag::new(*t)).collect();
        it
    }

    #[test]
    fn upsert_search_and_delete() {
        let db = Db::open_in_memory().unwrap();
        let a = item("Rust Guide", "ownership e borrowing", &["rust", "lang"]);
        let b = item("Python", "decorators", &["lang"]);
        db.upsert_item(&a).unwrap();
        db.upsert_item(&b).unwrap();

        assert_eq!(
            db.search_ids("ownership", 10, SearchMode::Safe).unwrap(),
            [a.id]
        );
        assert_eq!(
            db.search_ids("", 10, SearchMode::Safe).unwrap(),
            Vec::<Uuid>::new()
        );
        assert_eq!(db.ids_with_tag("lang").unwrap().len(), 2);
        assert_eq!(
            db.ids_with_tag("Rust").unwrap(),
            Vec::<Uuid>::new(),
            "case-sensitive, como no Python"
        );

        assert!(db.delete_item(a.id).unwrap());
        assert!(!db.delete_item(a.id).unwrap());
        assert_eq!(
            db.search_ids("ownership", 10, SearchMode::Safe).unwrap(),
            Vec::<Uuid>::new()
        );
        assert_eq!(db.ids_with_tag("rust").unwrap(), Vec::<Uuid>::new());
    }

    #[test]
    fn upsert_replaces_index_rows_instead_of_duplicating() {
        let db = Db::open_in_memory().unwrap();
        let mut a = item("Um", "alfa", &["x"]);
        db.upsert_item(&a).unwrap();
        a.content = "beta".into();
        a.tags = vec![Tag::new("y")];
        db.upsert_item(&a).unwrap();

        assert_eq!(
            db.search_ids("alfa", 10, SearchMode::Safe).unwrap(),
            Vec::<Uuid>::new()
        );
        assert_eq!(db.search_ids("beta", 10, SearchMode::Safe).unwrap(), [a.id]);
        assert_eq!(db.ids_with_tag("x").unwrap(), Vec::<Uuid>::new());
        assert_eq!(db.ids_with_tag("y").unwrap(), [a.id]);
        assert_eq!(db.all_item_ids().unwrap(), [a.id]);
    }

    #[test]
    fn search_is_ranked_and_limited() {
        let db = Db::open_in_memory().unwrap();
        let weak = item(
            "nota",
            "rust aparece uma vez entre muitas outras palavras sem relação alguma",
            &[],
        );
        let strong = item("rust rust", "rust rust rust", &[]);
        db.upsert_item(&weak).unwrap();
        db.upsert_item(&strong).unwrap();
        assert_eq!(
            db.search_ids("rust", 10, SearchMode::Safe).unwrap()[0],
            strong.id
        );
        assert_eq!(db.search_ids("rust", 1, SearchMode::Safe).unwrap().len(), 1);
    }

    #[test]
    fn list_is_newest_first_and_paged() {
        let db = Db::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for n in 0..5 {
            let mut it = item(&format!("n{n}"), "c", &[]);
            it.updated_at += chrono::Duration::seconds(n);
            ids.push(it.id);
            db.upsert_item(&it).unwrap();
        }
        ids.reverse();
        assert_eq!(db.list_item_ids(0, 3).unwrap(), ids[..3]);
        assert_eq!(db.list_item_ids(3, 3).unwrap(), ids[3..]);
        assert_eq!(db.list_item_ids(9, 3).unwrap(), Vec::<Uuid>::new());
    }

    #[test]
    fn tag_listing_includes_tags_only_present_on_items() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_item(&item("a", "c", &["so-em-item"])).unwrap();
        db.upsert_tag(&Tag {
            name: "cadastrada".into(),
            color: Some("red".into()),
            description: None,
        })
        .unwrap();
        let names: Vec<String> = db
            .list_tags()
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, ["cadastrada", "so-em-item"]);
        assert!(
            db.delete_tag_rows("so-em-item").unwrap(),
            "removeu associações mesmo sem linha em tags"
        );
        assert!(!db.delete_tag_rows("so-em-item").unwrap());
    }

    #[test]
    fn merge_tag_rows_does_not_duplicate_links() {
        let db = Db::open_in_memory().unwrap();
        let both = item("a", "c", &["old", "new"]);
        let only_old = item("b", "c", &["old"]);
        db.upsert_item(&both).unwrap();
        db.upsert_item(&only_old).unwrap();
        db.merge_tag_rows("old", "new").unwrap();
        let mut got = db.ids_with_tag("new").unwrap();
        got.sort();
        let mut want = vec![both.id, only_old.id];
        want.sort();
        assert_eq!(got, want);
        assert_eq!(db.ids_with_tag("old").unwrap(), Vec::<Uuid>::new());
    }

    #[test]
    fn file_db_uses_wal_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/chieko.db");
        let a = item("persistente", "c", &[]);
        Db::open(&path).unwrap().upsert_item(&a).unwrap();

        let db = Db::open(&path).unwrap();
        assert_eq!(db.all_item_ids().unwrap(), [a.id]);
        let mode: String = db
            .with(|c| Ok(c.pragma_query_value(None, "journal_mode", |r| r.get(0))?))
            .unwrap();
        assert_eq!(mode, "wal");
    }
}
