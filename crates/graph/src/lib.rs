//! Grafo de conhecimento com persistência SQLite e extração baseada em regex.
//!
//! Componentes:
//! - Modelos tipados: `Entity`, `EntityType`, `Relationship`, `GraphError`.
//! - Persistência SQLite (`GraphStore`): WAL + `busy_timeout=5000` + `foreign_keys=ON`,
//!   usando exatamente o DDL de `graph_entities` e `graph_edges` de `crates/store/src/schema.rs`.
//! - Grafo em memória (`KnowledgeGraph`): `petgraph::stable_graph::StableDiGraph` (preserva
//!   arestas paralelas, `KG-1`), `add_entity`, `add_relationship`, `load`, `get_neighbors`
//!   (BFS não-direcionado com ordenação determinística por nome/id, `KG-3`) e `find_path`
//!   (BFS direcionado mais curto).
//! - Analytics determinísticos sobre `petgraph` (ADR-003, Alternativa A): `hubs`/`hubs_by`
//!   (grau total/entrada/saída), `pagerank`/`pagerank_unweighted` (damping validado em
//!   `(0, 1)`), `stats`, `entities_by_type`, `subgraph_by_type` e `induced_subgraph`; mais
//!   `remove_entity`/`remove_relationship` com cascata. O contrato de determinismo está na
//!   documentação de [`KnowledgeGraph`].
//! - `EntityExtractor` síncrono (`KG-9`) com `regex` para `URL`, `EMAIL` (corrigindo
//!   `KG-6`: sem `|` literal no TLD; trim de pontuação final em URL `KG-7` documentado),
//!   `ACRONYM` e `VERSION`, com dedup por valor literal preservando a ordem dos padrões.

mod extractor;
mod graph;
mod models;
mod store;

pub use extractor::{EntityExtractor, PATTERNS};
pub use graph::{DegreeMetric, GraphStats, Hub, KnowledgeGraph, RankedEntity, Subgraph};
pub use models::{Entity, EntityType, GraphError, Relationship};
pub use store::GraphStore;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use uuid::Uuid;

    fn temp_db() -> GraphStore {
        GraphStore::open_in_memory().unwrap()
    }

    #[test]
    fn graph_store_upsert_and_load_entity() {
        let store = temp_db();
        let entity = Entity {
            id: Uuid::new_v4(),
            name: "Test Entity".to_owned(),
            entity_type: EntityType::Concept,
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
    fn graph_store_upsert_and_load_relationship() {
        let store = temp_db();
        let src = Entity {
            id: Uuid::new_v4(),
            name: "Source".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let dst = Entity {
            id: Uuid::new_v4(),
            name: "Target".to_owned(),
            entity_type: EntityType::Concept,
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
    fn graph_store_persists_parallel_edges() {
        let store = temp_db();
        let src = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let dst = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: EntityType::Concept,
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
        let ids: HashSet<_> = edges.iter().map(|e| e.id).collect();
        assert!(ids.contains(&rel1.id));
        assert!(ids.contains(&rel2.id));
    }

    #[test]
    fn knowledge_graph_add_entity_and_relationship() {
        let store = temp_db();
        let mut graph = KnowledgeGraph::new(store);

        let entity = Entity {
            id: Uuid::new_v4(),
            name: "Test".to_owned(),
            entity_type: EntityType::Concept,
            description: Some("desc".to_owned()),
            properties: Default::default(),
        };
        let entity_id = entity.id;
        graph.add_entity(entity).unwrap();

        let loaded = graph.get_entity(entity_id).unwrap();
        assert_eq!(loaded.name, "Test");
    }

    #[test]
    fn knowledge_graph_load_from_empty_store() {
        let store = temp_db();
        let mut graph = KnowledgeGraph::new(store);
        graph.load().unwrap();

        assert!(graph.get_all_entities().is_empty());
    }

    #[test]
    fn knowledge_graph_load_persists_entities_and_relationships() {
        let store = temp_db();
        let src = Entity {
            id: Uuid::new_v4(),
            name: "Source".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let dst = Entity {
            id: Uuid::new_v4(),
            name: "Target".to_owned(),
            entity_type: EntityType::Concept,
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
            evidence: None,
        };
        store.upsert_relationship(&rel).unwrap();

        let mut graph = KnowledgeGraph::new(store);
        graph.load().unwrap();

        assert_eq!(graph.get_all_entities().len(), 2);
        let neighbors = graph.get_neighbors(src.id, 1).unwrap();
        assert_eq!(neighbors.len(), 1);
        assert_eq!(neighbors[0].id, dst.id);
    }

    #[test]
    fn knowledge_graph_get_neighbors_deterministic() {
        let store = temp_db();
        let mut graph = KnowledgeGraph::new(store);

        let a = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let b = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let c = Entity {
            id: Uuid::new_v4(),
            name: "C".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        graph.add_entity(a.clone()).unwrap();
        graph.add_entity(b.clone()).unwrap();
        graph.add_entity(c.clone()).unwrap();

        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: a.id,
                target_id: b.id,
                relationship_type: "relates_to".to_owned(),
                weight: 1.0,
                properties: Default::default(),
                evidence: None,
            })
            .unwrap();
        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: a.id,
                target_id: c.id,
                relationship_type: "relates_to".to_owned(),
                weight: 1.0,
                properties: Default::default(),
                evidence: None,
            })
            .unwrap();

        let neighbors = graph.get_neighbors(a.id, 1).unwrap();
        assert_eq!(neighbors.len(), 2);
        // Should be deterministic: sorted by name then id
        assert_eq!(neighbors[0].name, "B");
        assert_eq!(neighbors[1].name, "C");
    }

    #[test]
    fn knowledge_graph_find_path_directed_bfs() {
        let store = temp_db();
        let mut graph = KnowledgeGraph::new(store);

        let a = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let b = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let c = Entity {
            id: Uuid::new_v4(),
            name: "C".to_owned(),
            entity_type: EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        graph.add_entity(a.clone()).unwrap();
        graph.add_entity(b.clone()).unwrap();
        graph.add_entity(c.clone()).unwrap();

        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: a.id,
                target_id: b.id,
                relationship_type: "relates_to".to_owned(),
                weight: 1.0,
                properties: Default::default(),
                evidence: None,
            })
            .unwrap();
        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: b.id,
                target_id: c.id,
                relationship_type: "relates_to".to_owned(),
                weight: 1.0,
                properties: Default::default(),
                evidence: None,
            })
            .unwrap();

        let path = graph.find_path(a.id, c.id).unwrap();
        assert_eq!(path.len(), 3);
        assert_eq!(path[0].id, a.id);
        assert_eq!(path[1].id, b.id);
        assert_eq!(path[2].id, c.id);

        // No path in reverse direction
        let no_path = graph.find_path(c.id, a.id).unwrap();
        assert!(no_path.is_empty());
    }

    #[test]
    fn entity_extractor_url_basic() {
        let text = "Visit https://example.com for more info.";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].entity_type, EntityType::Url);
        assert_eq!(entities[0].name, "https://example.com");
    }

    #[test]
    fn entity_extractor_email_no_pipe_in_tld() {
        // KG-6: the old regex had [A-Z|a-z] which matches literal '|'
        let text = "Contact: user@example.com";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].entity_type, EntityType::Email);
        assert_eq!(entities[0].name, "user@example.com");
    }

    #[test]
    fn entity_extractor_email_rejects_pipe_in_tld() {
        // The corrected regex should NOT match "user@example|com"
        let text = "Bad: user@example|com";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        // Should not extract an email from this
        assert_eq!(entities.len(), 0);
    }

    #[test]
    fn entity_extractor_url_trim_trailing_punctuation() {
        // KG-7: trim trailing punctuation from URLs
        let text = "Visit https://example.com/foo. And more";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].name, "https://example.com/foo");
    }

    #[test]
    fn entity_extractor_url_trim_multiple_punctuation() {
        let text = "See https://example.com), https://test.org, and https://foo.net;";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        assert_eq!(entities.len(), 3);
        assert_eq!(entities[0].name, "https://example.com");
        assert_eq!(entities[1].name, "https://test.org");
        assert_eq!(entities[2].name, "https://foo.net");
    }

    #[test]
    fn entity_extractor_acronym() {
        let text = "NASA and FBI are acronyms";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        let acronyms: Vec<_> = entities
            .iter()
            .filter(|e| e.entity_type == EntityType::Acronym)
            .collect();
        assert_eq!(acronyms.len(), 2);
    }

    #[test]
    fn entity_extractor_version() {
        let text = "Version 1.2.3 and v2.0";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        let versions: Vec<_> = entities
            .iter()
            .filter(|e| e.entity_type == EntityType::Version)
            .collect();
        assert_eq!(versions.len(), 2);
    }

    #[test]
    fn entity_extractor_dedup_preserves_order() {
        // Same value from different patterns should only appear once (first pattern wins)
        let text = "MCP is an acronym and also a version 1.0";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        let mcp_entities: Vec<_> = entities.iter().filter(|e| e.name == "MCP").collect();
        assert_eq!(mcp_entities.len(), 1, "MCP should appear once");
        assert_eq!(
            mcp_entities[0].entity_type,
            EntityType::Acronym,
            "first pattern wins"
        );
    }

    #[test]
    fn entity_extractor_multiple_types_same_text() {
        let text = "Visit https://example.com or email test@example.com";
        let extractor = EntityExtractor::new();
        let entities = extractor.extract(text);
        assert_eq!(entities.len(), 2);
        let types: Vec<_> = entities.iter().map(|e| e.entity_type).collect();
        assert!(types.contains(&EntityType::Url));
        assert!(types.contains(&EntityType::Email));
    }
}
