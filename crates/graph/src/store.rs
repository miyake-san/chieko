//! Persistência SQLite para o grafo de conhecimento (`GraphStore`).
//!
//! - WAL + `busy_timeout=5000` + `foreign_keys=ON`.
//! - DDL idêntico ao de `crates/store/src/schema.rs`: `graph_entities` e `graph_edges`.
//! - Operações: `upsert_entity`, `upsert_relationship`, `get_entity`, `get_relationship`,
//!   `list_outgoing_edges`, `list_incoming_edges`, `list_all_entities`.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::models::{Entity, EntityType, GraphError, Relationship};

/// Store para persistência do grafo em SQLite.
#[derive(Debug)]
pub struct GraphStore {
    conn: Mutex<Connection>,
}

impl GraphStore {
    /// Abre (criando) o arquivo, ativa WAL/`busy_timeout=5000`/`foreign_keys=ON` e migra o esquema.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de criação do diretório pai.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, GraphError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                GraphError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
            })?;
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
    pub fn open_in_memory() -> Result<Self, GraphError> {
        let conn = Connection::open_in_memory()?;
        Self::finish(conn)
    }

    fn finish(conn: Connection) -> Result<Self, GraphError> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.execute_batch(DDL)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Executa `f` com a conexão. Se uma thread entrou em pânico segurando o lock, o
    /// envenenamento é ignorado (a conexão do SQLite continua íntegra).
    fn with<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, GraphError>,
    ) -> Result<T, GraphError> {
        let mut guard = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    /// Insere/atualiza uma entidade.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de serialização JSON.
    pub fn upsert_entity(&self, entity: &Entity) -> Result<(), GraphError> {
        self.with(|conn| {
            let tx = conn.transaction()?;

            let description = entity.description.as_deref();

            tx.execute(
                "INSERT INTO graph_entities
                   (id, name, entity_type, description, properties_json, source_ids_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name, entity_type = excluded.entity_type,
                   description = excluded.description, properties_json = excluded.properties_json,
                   source_ids_json = excluded.source_ids_json",
                params![
                    entity.id.to_string(),
                    entity.name,
                    entity.entity_type.as_str(),
                    description,
                    serde_json::to_string(&entity.properties)?,
                    "[]",
                ],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Insere/atualiza um relacionamento.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de serialização JSON.
    pub fn upsert_relationship(&self, relationship: &Relationship) -> Result<(), GraphError> {
        self.with(|conn| {
            let tx = conn.transaction()?;

            // Verifica se source e target existem
            let source_exists: bool = tx
                .query_row(
                    "SELECT 1 FROM graph_entities WHERE id = ?1",
                    [relationship.source_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .is_some();
            let target_exists: bool = tx
                .query_row(
                    "SELECT 1 FROM graph_entities WHERE id = ?1",
                    [relationship.target_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .is_some();

            if !source_exists {
                return Err(GraphError::ReferencedEntityNotFound(relationship.source_id));
            }
            if !target_exists {
                return Err(GraphError::ReferencedEntityNotFound(relationship.target_id));
            }

            tx.execute(
                "INSERT INTO graph_edges
                   (id, source_id, target_id, relationship_type, weight, properties_json, evidence)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                   source_id = excluded.source_id, target_id = excluded.target_id,
                   relationship_type = excluded.relationship_type, weight = excluded.weight,
                   properties_json = excluded.properties_json, evidence = excluded.evidence",
                params![
                    relationship.id.to_string(),
                    relationship.source_id.to_string(),
                    relationship.target_id.to_string(),
                    relationship.relationship_type,
                    relationship.weight,
                    serde_json::to_string(&relationship.properties)?,
                    relationship.evidence.as_deref(),
                ],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Busca entidade por ID.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de deserialização JSON.
    #[allow(clippy::unwrap_used)]
    pub fn get_entity(&self, id: Uuid) -> Result<Option<Entity>, GraphError> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, entity_type, description, properties_json, source_ids_json
                 FROM graph_entities WHERE id = ?1",
            )?;
            let entity = stmt
                .query_row([id.to_string()], |row| {
                    Ok(Entity {
                        id: Uuid::parse_str(&row.get::<_, String>(0)?).unwrap(),
                        name: row.get(1)?,
                        entity_type: EntityType::parse(&row.get::<_, String>(2)?),
                        description: row.get(3)?,
                        properties: serde_json::from_str(&row.get::<_, String>(4)?)
                            .unwrap_or_default(),
                    })
                })
                .optional()?;
            Ok(entity)
        })
    }

    /// Busca relacionamento por ID.
    ///
    /// # Errors
    ///
    /// Erros do SQLite ou de deserialização JSON.
    #[allow(clippy::unwrap_used)]
    pub fn get_relationship(&self, id: Uuid) -> Result<Option<Relationship>, GraphError> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, source_id, target_id, relationship_type, weight, properties_json, evidence
                 FROM graph_edges WHERE id = ?1",
            )?;
            let rel = stmt.query_row([id.to_string()], |row| {
                Ok(Relationship {
                    id: Uuid::parse_str(&row.get::<_, String>(0)?).unwrap(),
                    source_id: Uuid::parse_str(&row.get::<_, String>(1)?).unwrap(),
                    target_id: Uuid::parse_str(&row.get::<_, String>(2)?).unwrap(),
                    relationship_type: row.get(3)?,
                    weight: row.get(4)?,
                    properties: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                    evidence: row.get(6)?,
                })
            }).optional()?;
            Ok(rel)
        })
    }

    /// Lista arestas de saída de uma entidade.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    #[allow(clippy::unwrap_used)]
    pub fn list_outgoing_edges(&self, source_id: Uuid) -> Result<Vec<Relationship>, GraphError> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, source_id, target_id, relationship_type, weight, properties_json, evidence
                 FROM graph_edges WHERE source_id = ?1 ORDER BY id",
            )?;
            let rows = stmt.query_map([source_id.to_string()], |row| {
                Ok(Relationship {
                    id: Uuid::parse_str(&row.get::<_, String>(0)?).unwrap(),
                    source_id: Uuid::parse_str(&row.get::<_, String>(1)?).unwrap(),
                    target_id: Uuid::parse_str(&row.get::<_, String>(2)?).unwrap(),
                    relationship_type: row.get(3)?,
                    weight: row.get(4)?,
                    properties: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                    evidence: row.get(6)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(GraphError::Database)
        })
    }

    /// Lista arestas de entrada de uma entidade.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    #[allow(clippy::unwrap_used)]
    pub fn list_incoming_edges(&self, target_id: Uuid) -> Result<Vec<Relationship>, GraphError> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, source_id, target_id, relationship_type, weight, properties_json, evidence
                 FROM graph_edges WHERE target_id = ?1 ORDER BY id",
            )?;
            let rows = stmt.query_map([target_id.to_string()], |row| {
                Ok(Relationship {
                    id: Uuid::parse_str(&row.get::<_, String>(0)?).unwrap(),
                    source_id: Uuid::parse_str(&row.get::<_, String>(1)?).unwrap(),
                    target_id: Uuid::parse_str(&row.get::<_, String>(2)?).unwrap(),
                    relationship_type: row.get(3)?,
                    weight: row.get(4)?,
                    properties: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                    evidence: row.get(6)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(GraphError::Database)
        })
    }

    /// Lista todas as entidades.
    ///
    /// # Errors
    ///
    /// Erros do SQLite.
    #[allow(clippy::unwrap_used)]
    pub fn list_all_entities(&self) -> Result<Vec<Entity>, GraphError> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, entity_type, description, properties_json, source_ids_json
                 FROM graph_entities ORDER BY name, id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(Entity {
                    id: Uuid::parse_str(&row.get::<_, String>(0)?).unwrap(),
                    name: row.get(1)?,
                    entity_type: EntityType::parse(&row.get::<_, String>(2)?),
                    description: row.get(3)?,
                    properties: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(GraphError::Database)
        })
    }

    /// Verifica se entidade existe.
    pub fn entity_exists(&self, id: Uuid) -> Result<bool, GraphError> {
        self.with(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM graph_entities WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )?;
            Ok(count > 0)
        })
    }
}

/// DDL idêntico ao de `crates/store/src/schema.rs` para `graph_entities` e `graph_edges`.
const DDL: &str = "
CREATE TABLE IF NOT EXISTS graph_entities (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, entity_type TEXT NOT NULL, description TEXT,
  properties_json TEXT NOT NULL DEFAULT '{}', source_ids_json TEXT NOT NULL DEFAULT '[]');
CREATE TABLE IF NOT EXISTS graph_edges (
  id TEXT PRIMARY KEY, source_id TEXT NOT NULL, target_id TEXT NOT NULL,
  relationship_type TEXT NOT NULL, weight REAL NOT NULL DEFAULT 1.0,
  properties_json TEXT NOT NULL DEFAULT '{}', evidence TEXT);
CREATE INDEX IF NOT EXISTS idx_graph_edges_source ON graph_edges(source_id);
CREATE INDEX IF NOT EXISTS idx_graph_edges_target ON graph_edges(target_id);
";

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_store() -> GraphStore {
        GraphStore::open_in_memory().unwrap()
    }

    #[test]
    fn store_upsert_and_get_entity() {
        let store = temp_store();
        let entity = Entity {
            id: Uuid::new_v4(),
            name: "Test Entity".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: Some("A test entity".to_owned()),
            properties: Default::default(),
        };
        store.upsert_entity(&entity).unwrap();

        let loaded = store.get_entity(entity.id).unwrap().unwrap();
        assert_eq!(loaded.name, entity.name);
        assert_eq!(loaded.entity_type, entity.entity_type);
        assert_eq!(loaded.description, entity.description);
    }

    #[test]
    fn store_upsert_and_get_relationship() {
        let store = temp_store();
        let src = Entity {
            id: Uuid::new_v4(),
            name: "Source".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let dst = Entity {
            id: Uuid::new_v4(),
            name: "Target".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        store.upsert_entity(&src).unwrap();
        store.upsert_entity(&dst).unwrap();

        let rel = Relationship {
            id: Uuid::new_v4(),
            source_id: src.id,
            target_id: dst.id,
            relationship_type: "relates_to".to_owned(),
            weight: 1.0,
            properties: Default::default(),
            evidence: Some("test evidence".to_owned()),
        };
        store.upsert_relationship(&rel).unwrap();

        let loaded = store.get_relationship(rel.id).unwrap().unwrap();
        assert_eq!(loaded.source_id, src.id);
        assert_eq!(loaded.target_id, dst.id);
        assert_eq!(loaded.relationship_type, "relates_to");
        assert_eq!(loaded.weight, 1.0);
        assert_eq!(loaded.evidence, Some("test evidence".to_owned()));
    }

    #[test]
    fn store_rejects_relationship_with_missing_entities() {
        let store = temp_store();
        let rel = Relationship {
            id: Uuid::new_v4(),
            source_id: Uuid::new_v4(),
            target_id: Uuid::new_v4(),
            relationship_type: "relates_to".to_owned(),
            weight: 1.0,
            properties: Default::default(),
            evidence: None,
        };
        let err = store.upsert_relationship(&rel).unwrap_err();
        assert!(matches!(
            err,
            crate::models::GraphError::ReferencedEntityNotFound(_)
        ));
    }

    #[test]
    fn store_persists_parallel_edges() {
        let store = temp_store();
        let src = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let dst = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        store.upsert_entity(&src).unwrap();
        store.upsert_entity(&dst).unwrap();

        let rel1 = Relationship {
            id: Uuid::new_v4(),
            source_id: src.id,
            target_id: dst.id,
            relationship_type: "relates_to".to_owned(),
            weight: 1.0,
            properties: Default::default(),
            evidence: Some("first".to_owned()),
        };
        let rel2 = Relationship {
            id: Uuid::new_v4(),
            source_id: src.id,
            target_id: dst.id,
            relationship_type: "relates_to".to_owned(),
            weight: 0.5,
            properties: Default::default(),
            evidence: Some("second".to_owned()),
        };
        store.upsert_relationship(&rel1).unwrap();
        store.upsert_relationship(&rel2).unwrap();

        let edges = store.list_outgoing_edges(src.id).unwrap();
        assert_eq!(edges.len(), 2, "parallel edges preserved");
        let ids: std::collections::HashSet<_> = edges.iter().map(|e| e.id).collect();
        assert!(ids.contains(&rel1.id));
        assert!(ids.contains(&rel2.id));
    }
}
