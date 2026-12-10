//! Grafo em memória (`KnowledgeGraph`) sobre `petgraph::stable_graph::StableDiGraph`.
//!
//! - Preserva arestas paralelas (`KG-1`): `StableGraph` permite múltiplas arestas entre
//!   o mesmo par de nós.
//! - `add_entity` / `add_relationship`: gravam no `GraphStore` e atualizam o cache em memória
//!   com semântica de **upsert por `id`** (repetir o mesmo `id` atualiza, não duplica, tal
//!   como o `ON CONFLICT(id)` do SQLite).
//! - `remove_entity` / `remove_relationship`: remoção atômica no store + cache (remover uma
//!   entidade remove também suas arestas incidentes).
//! - `load()`: reconstrói o grafo a partir do SQLite (entidades + relacionamentos).
//! - `get_neighbors`: BFS **não-direcionado** (sucessores ∪ predecessores) até `max_depth`,
//!   ordem determinística por `name` depois `id` (`KG-3`).
//! - `find_path`: BFS **direcionado** (caminho mais curto em número de arestas), `KG-2`.
//! - Analytics determinísticos (ADR-003, Alternativa A): [`KnowledgeGraph::hubs`],
//!   [`KnowledgeGraph::hubs_by`], [`KnowledgeGraph::pagerank`],
//!   [`KnowledgeGraph::pagerank_unweighted`], [`KnowledgeGraph::stats`],
//!   [`KnowledgeGraph::entities_by_type`], [`KnowledgeGraph::subgraph_by_type`] e
//!   [`KnowledgeGraph::induced_subgraph`].
//!
//! # Contrato de determinismo dos analytics
//!
//! Todos os resultados dependem **apenas do conteúdo** do grafo (entidades e arestas, com seus
//! `id`s), nunca da ordem de inserção nem da ordem interna do `petgraph`:
//!
//! - entidades são ordenadas por `(name, id)` (comparação byte a byte de `name`, depois `Uuid`);
//! - arestas são ordenadas por `(origem, destino, id)` antes de qualquer soma de ponto flutuante,
//!   de modo que o `PageRank` é **bit-a-bit idêntico** para o mesmo conteúdo;
//! - o `PageRank` usa um número **fixo** de iterações (sem critério de parada por tolerância).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};

use petgraph::Direction;
use petgraph::stable_graph::{EdgeIndex, NodeIndex, StableDiGraph};
use petgraph::visit::{EdgeRef, IntoEdgeReferences, IntoNodeReferences, VisitMap, Visitable};
use uuid::Uuid;

use crate::models::{Entity, EntityType, GraphError, Relationship};
use crate::store::GraphStore;

/// Dados do nó no grafo.
#[derive(Debug, Clone)]
struct NodeData {
    entity: Entity,
}

/// Dados da aresta no grafo.
#[derive(Debug, Clone)]
struct EdgeData {
    relationship: Relationship,
}

/// Métrica de grau usada para ranquear hubs.
///
/// O grau conta **arestas**, não vizinhos distintos: arestas paralelas (`KG-1`) contam cada
/// uma; um auto-laço (`A → A`) conta 1 na entrada **e** 1 na saída (2 no total).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DegreeMetric {
    /// Entrada + saída.
    #[default]
    Total,
    /// Apenas arestas de entrada (backlinks).
    In,
    /// Apenas arestas de saída.
    Out,
}

/// Entidade com seus graus, resultado de [`KnowledgeGraph::hubs`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hub<'a> {
    /// Entidade.
    pub entity: &'a Entity,
    /// Número de arestas de entrada (paralelas contam individualmente).
    pub in_degree: usize,
    /// Número de arestas de saída (paralelas contam individualmente).
    pub out_degree: usize,
}

impl Hub<'_> {
    /// Grau total (`in_degree + out_degree`).
    #[must_use]
    pub fn total_degree(&self) -> usize {
        self.in_degree + self.out_degree
    }

    /// Grau segundo a métrica dada.
    #[must_use]
    pub fn degree(&self, metric: DegreeMetric) -> usize {
        match metric {
            DegreeMetric::Total => self.total_degree(),
            DegreeMetric::In => self.in_degree,
            DegreeMetric::Out => self.out_degree,
        }
    }
}

/// Entidade com sua pontuação de `PageRank`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RankedEntity<'a> {
    /// Entidade.
    pub entity: &'a Entity,
    /// Pontuação; a soma sobre todas as entidades é ≈ 1.0.
    pub score: f64,
}

/// Contagens agregadas do grafo em memória, resultado de [`KnowledgeGraph::stats`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphStats {
    /// Número de entidades (nós).
    pub entity_count: usize,
    /// Número de relacionamentos (arestas; paralelas contam individualmente).
    pub relationship_count: usize,
    /// Entidades sem nenhuma aresta (entrada ou saída).
    pub isolated_count: usize,
    /// Contagem por tipo, apenas tipos presentes, ordenada por `EntityType::as_str`.
    pub entities_by_type: Vec<(EntityType, usize)>,
}

/// Subgrafo induzido: entidades selecionadas e as arestas com **ambas** as pontas nelas.
#[derive(Debug, Clone, PartialEq)]
pub struct Subgraph<'a> {
    /// Entidades, ordenadas por `(name, id)`.
    pub entities: Vec<&'a Entity>,
    /// Relacionamentos internos ao conjunto, ordenados por `id`.
    pub relationships: Vec<&'a Relationship>,
}

/// Ordem canônica de entidades: `name` e depois `id` (`KG-3`).
fn entity_order(a: &Entity, b: &Entity) -> Ordering {
    a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id))
}

/// Grafo de conhecimento em memória com persistência SQLite.
///
/// # Contrato de determinismo dos analytics
///
/// `hubs`, `hubs_by`, `pagerank`, `pagerank_unweighted`, `entities_by_type`, `stats`,
/// `subgraph_by_type` e `induced_subgraph` dependem **apenas do conteúdo** do grafo
/// (entidades e arestas, com seus `id`s), nunca da ordem de inserção nem da ordem interna do
/// `petgraph`:
///
/// - entidades são ordenadas por `(name, id)` (`name` byte a byte, depois `Uuid`);
/// - arestas são ordenadas por `(origem, destino, id)` antes de qualquer soma de ponto
///   flutuante, de modo que o `PageRank` é **bit-a-bit idêntico** para o mesmo conteúdo;
/// - o `PageRank` usa um número **fixo** de iterações (sem parada por tolerância).
#[derive(Debug)]
pub struct KnowledgeGraph {
    store: GraphStore,
    graph: StableDiGraph<NodeData, EdgeData>,
    node_map: HashMap<Uuid, NodeIndex>,
    edge_map: HashMap<Uuid, EdgeIndex>,
}

impl KnowledgeGraph {
    /// Cria um novo grafo vazio com o store dado.
    #[must_use]
    pub fn new(store: GraphStore) -> Self {
        Self {
            store,
            graph: StableDiGraph::new(),
            node_map: HashMap::new(),
            edge_map: HashMap::new(),
        }
    }

    /// Retorna referência ao store subjacente.
    #[must_use]
    pub fn store(&self) -> &GraphStore {
        &self.store
    }

    /// Adiciona (ou atualiza, se o `id` já existe) uma entidade e persiste no store.
    ///
    /// # Errors
    ///
    /// Erros do banco de dados.
    pub fn add_entity(&mut self, entity: Entity) -> Result<(), GraphError> {
        self.store.upsert_entity(&entity)?;
        self.index_entity(entity);
        Ok(())
    }

    /// Adiciona (ou atualiza, se o `id` já existe) um relacionamento e persiste no store.
    ///
    /// # Errors
    ///
    /// Erros do banco de dados ou entidade referenciada não existe.
    pub fn add_relationship(&mut self, relationship: Relationship) -> Result<(), GraphError> {
        // Verifica se as entidades existem no store
        if !self.store.entity_exists(relationship.source_id)? {
            return Err(crate::models::GraphError::ReferencedEntityNotFound(
                relationship.source_id,
            ));
        }
        if !self.store.entity_exists(relationship.target_id)? {
            return Err(crate::models::GraphError::ReferencedEntityNotFound(
                relationship.target_id,
            ));
        }

        self.store.upsert_relationship(&relationship)?;
        self.index_relationship(relationship);
        Ok(())
    }

    /// Remove uma entidade **e todas as suas arestas incidentes**, no store (transação única) e
    /// no cache em memória. Retorna `true` se a entidade existia em algum dos dois.
    ///
    /// # Errors
    ///
    /// Erros do banco de dados; em caso de erro o cache em memória **não** é alterado.
    pub fn remove_entity(&mut self, id: Uuid) -> Result<bool, GraphError> {
        let removed_from_store = self.store.delete_entity(id)?;
        let removed_from_memory = self.evict_entity(id);
        Ok(removed_from_store || removed_from_memory)
    }

    /// Remove um relacionamento no store e no cache. Retorna `true` se existia em algum dos dois.
    ///
    /// # Errors
    ///
    /// Erros do banco de dados; em caso de erro o cache em memória **não** é alterado.
    pub fn remove_relationship(&mut self, id: Uuid) -> Result<bool, GraphError> {
        let removed_from_store = self.store.delete_relationship(id)?;
        let removed_from_memory = self.evict_relationship(id);
        Ok(removed_from_store || removed_from_memory)
    }

    /// Reconstrói o grafo em memória a partir do store (SQLite).
    ///
    /// Arestas cujas pontas não existem em `graph_entities` são ignoradas.
    ///
    /// # Errors
    ///
    /// Erros do banco de dados.
    pub fn load(&mut self) -> Result<(), GraphError> {
        self.graph = StableDiGraph::new();
        self.node_map.clear();
        self.edge_map.clear();

        for entity in self.store.list_all_entities()? {
            self.index_entity(entity);
        }
        for rel in self.store.list_all_relationships()? {
            self.index_relationship(rel);
        }

        Ok(())
    }

    /// Retorna a entidade por ID (do cache em memória).
    #[must_use]
    pub fn get_entity(&self, id: Uuid) -> Option<&Entity> {
        self.node_map
            .get(&id)
            .and_then(|&idx| self.graph.node_weight(idx))
            .map(|n| &n.entity)
    }

    /// Retorna o relacionamento por ID (do cache em memória).
    #[must_use]
    pub fn get_relationship(&self, id: Uuid) -> Option<&Relationship> {
        self.edge_map
            .get(&id)
            .and_then(|&idx| self.graph.edge_weight(idx))
            .map(|e| &e.relationship)
    }

    /// Retorna todas as entidades do cache em memória (ordem de inserção interna; para ordem
    /// canônica use [`KnowledgeGraph::entities_by_type`] ou [`KnowledgeGraph::induced_subgraph`]).
    #[must_use]
    pub fn get_all_entities(&self) -> Vec<&Entity> {
        self.graph
            .node_references()
            .map(|(_, n)| &n.entity)
            .collect()
    }

    /// Retorna todos os relacionamentos do cache em memória, ordenados por `id`.
    #[must_use]
    pub fn get_all_relationships(&self) -> Vec<&Relationship> {
        let mut rels: Vec<&Relationship> = self
            .graph
            .edge_references()
            .map(|e| &e.weight().relationship)
            .collect();
        rels.sort_by_key(|r| r.id);
        rels
    }

    /// Retorna vizinhos até `max_depth` saltos (BFS **não-direcionado**).
    ///
    /// Ordem determinística: por `name` depois `id` (`KG-3`).
    ///
    /// # Errors
    ///
    /// Erro se a entidade não existe no cache.
    pub fn get_neighbors(
        &self,
        entity_id: Uuid,
        max_depth: usize,
    ) -> Result<Vec<&Entity>, GraphError> {
        let start_idx = self
            .node_map
            .get(&entity_id)
            .ok_or(crate::models::GraphError::EntityNotFound(entity_id))?;

        let mut visited = HashSet::new();
        let mut current_layer = vec![*start_idx];
        visited.insert(*start_idx);

        for _ in 0..max_depth {
            let mut next_layer = Vec::new();
            for node_idx in current_layer {
                // Sucessores (arestas de saída)
                for edge in self.graph.edges(node_idx) {
                    let target = edge.target();
                    if visited.insert(target) {
                        next_layer.push(target);
                    }
                }
                // Predecessores (arestas de entrada) — BFS não-direcionado
                for edge in self.graph.edges_directed(node_idx, Direction::Incoming) {
                    let source = edge.source();
                    if visited.insert(source) {
                        next_layer.push(source);
                    }
                }
            }
            current_layer = next_layer;
        }

        // Remove o nó inicial se foi adicionado (não deve, mas por segurança)
        visited.remove(start_idx);

        // Converte para entidades e ordena por name depois id
        let mut neighbors: Vec<&Entity> = visited
            .iter()
            .filter_map(|&idx| self.graph.node_weight(idx))
            .map(|n| &n.entity)
            .collect();
        neighbors.sort_by(|a, b| entity_order(a, b));
        Ok(neighbors)
    }

    /// Encontra o caminho mais curto (BFS **direcionado**) entre duas entidades.
    ///
    /// Retorna vetor de entidades no caminho (incluindo origem e destino).
    /// Retorna vetor vazio se não há caminho ou nó não existe.
    ///
    /// # Errors
    ///
    /// Erro se nó de origem não existe no cache.
    pub fn find_path(&self, source_id: Uuid, target_id: Uuid) -> Result<Vec<&Entity>, GraphError> {
        let source_idx = self
            .node_map
            .get(&source_id)
            .ok_or(crate::models::GraphError::EntityNotFound(source_id))?;
        let target_idx = self
            .node_map
            .get(&target_id)
            .ok_or(crate::models::GraphError::EntityNotFound(target_id))?;

        if source_idx == target_idx {
            return Ok(self
                .graph
                .node_weight(*source_idx)
                .map(|n| vec![&n.entity])
                .unwrap_or_default());
        }

        // BFS direcionado
        let mut queue = VecDeque::new();
        let mut visited = self.graph.visit_map();
        let mut prev = HashMap::new();

        queue.push_back(*source_idx);
        visited.visit(*source_idx);

        while let Some(current) = queue.pop_front() {
            if current == *target_idx {
                break;
            }
            for edge in self.graph.edges(current) {
                let next = edge.target();
                if !visited.is_visited(&next) {
                    visited.visit(next);
                    prev.insert(next, current);
                    queue.push_back(next);
                }
            }
        }

        if !visited.is_visited(target_idx) {
            return Ok(Vec::new());
        }

        // Reconstrói caminho; qualquer inconsistência (impossível por construção do BFS)
        // resulta em "sem caminho" em vez de pânico.
        let mut path = Vec::new();
        let mut current = *target_idx;
        while current != *source_idx {
            let Some(node) = self.graph.node_weight(current) else {
                return Ok(Vec::new());
            };
            path.push(&node.entity);
            let Some(&parent) = prev.get(&current) else {
                return Ok(Vec::new());
            };
            current = parent;
        }
        let Some(origin) = self.graph.node_weight(*source_idx) else {
            return Ok(Vec::new());
        };
        path.push(&origin.entity);
        path.reverse();
        Ok(path)
    }

    /// Verifica se entidade existe no cache.
    #[must_use]
    pub fn has_entity(&self, id: Uuid) -> bool {
        self.node_map.contains_key(&id)
    }

    // ------------------------------------------------------------------
    // Analytics determinísticos
    // ------------------------------------------------------------------

    /// Top `limit` hubs por **grau total** (entrada + saída). Atalho para
    /// `hubs_by(DegreeMetric::Total, limit)`; ver [`KnowledgeGraph::hubs_by`] para o contrato.
    #[must_use]
    pub fn hubs(&self, limit: usize) -> Vec<Hub<'_>> {
        self.hubs_by(DegreeMetric::Total, limit)
    }

    /// Top `limit` entidades por grau segundo `metric`.
    ///
    /// Contrato:
    /// - ordem: grau (métrica escolhida) **decrescente**, desempate por `name` crescente e
    ///   depois `id` crescente — independente da ordem de inserção;
    /// - arestas paralelas contam individualmente; auto-laço conta 1 em `in` e 1 em `out`;
    /// - entidades com grau **0** na métrica escolhida são omitidas (um hub tem conexões);
    /// - `limit == 0` ou grafo vazio resultam em `Vec` vazio. Nunca falha.
    #[must_use]
    pub fn hubs_by(&self, metric: DegreeMetric, limit: usize) -> Vec<Hub<'_>> {
        let mut hubs: Vec<Hub<'_>> = self
            .graph
            .node_references()
            .map(|(idx, node)| Hub {
                entity: &node.entity,
                in_degree: self.graph.edges_directed(idx, Direction::Incoming).count(),
                out_degree: self.graph.edges_directed(idx, Direction::Outgoing).count(),
            })
            .filter(|hub| hub.degree(metric) > 0)
            .collect();
        hubs.sort_by(|a, b| {
            b.degree(metric)
                .cmp(&a.degree(metric))
                .then_with(|| entity_order(a.entity, b.entity))
        });
        hubs.truncate(limit);
        hubs
    }

    /// `PageRank` **ponderado** pelos pesos das arestas.
    ///
    /// Contrato:
    /// - `damping` deve ser finito e estar no intervalo **aberto** `(0.0, 1.0)`; caso contrário
    ///   retorna [`GraphError::InvalidDamping`] (a validação ocorre antes de qualquer outra
    ///   coisa, inclusive em grafo vazio);
    /// - executa exatamente `iterations` passos (power iteration, sem parada antecipada);
    ///   `iterations == 0` devolve a distribuição inicial uniforme `1/n`;
    /// - a probabilidade de transição `u → v` é `W(u,v) / Σ W(u,·)`, onde `W(u,v)` é a **soma dos
    ///   pesos** das arestas paralelas `u → v`. Arestas com peso não finito ou `<= 0` são
    ///   ignoradas. Se o peso total de saída de `u` não é finito (overflow) ou é zero, `u` é
    ///   tratado como pendente;
    /// - nós pendentes (sem arestas de saída válidas, inclusive nós isolados) redistribuem
    ///   sua massa uniformemente entre todos os nós, então a soma dos scores permanece ≈ 1.0;
    /// - grafo vazio → `Ok(vec![])`; nó único → score 1.0;
    /// - saída ordenada por `score` decrescente (`f64::total_cmp`), desempate por `(name, id)`;
    /// - o resultado é bit-a-bit reprodutível para o mesmo conteúdo do grafo.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidDamping`] se `damping` não estiver em `(0.0, 1.0)`.
    ///
    /// # Examples
    ///
    /// ```
    /// use chieko_knowledge_graph::{Entity, EntityType, GraphStore, KnowledgeGraph, Relationship};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let mut kg = KnowledgeGraph::new(GraphStore::open_in_memory()?);
    /// let a = Entity::new("A", EntityType::Concept);
    /// let b = Entity::new("B", EntityType::Concept);
    /// let (a_id, b_id) = (a.id, b.id);
    /// kg.add_entity(a)?;
    /// kg.add_entity(b)?;
    /// kg.add_relationship(Relationship::new(a_id, b_id, "relates_to"))?;
    ///
    /// let ranks = kg.pagerank(0.85, 50)?;
    /// assert_eq!(ranks[0].entity.name, "B"); // B recebe o link
    /// assert!(kg.pagerank(1.0, 50).is_err()); // damping fora de (0, 1)
    /// # Ok(())
    /// # }
    /// ```
    pub fn pagerank(
        &self,
        damping: f64,
        iterations: usize,
    ) -> Result<Vec<RankedEntity<'_>>, GraphError> {
        self.pagerank_impl(damping, iterations, true)
    }

    /// `PageRank` **por contagem**: toda aresta vale 1 (ignora `Relationship::weight`), então
    /// arestas paralelas `u → v` acumulam. Mesmo contrato de [`KnowledgeGraph::pagerank`].
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidDamping`] se `damping` não estiver em `(0.0, 1.0)`.
    pub fn pagerank_unweighted(
        &self,
        damping: f64,
        iterations: usize,
    ) -> Result<Vec<RankedEntity<'_>>, GraphError> {
        self.pagerank_impl(damping, iterations, false)
    }

    fn pagerank_impl(
        &self,
        damping: f64,
        iterations: usize,
        weighted: bool,
    ) -> Result<Vec<RankedEntity<'_>>, GraphError> {
        if !(damping.is_finite() && damping > 0.0 && damping < 1.0) {
            return Err(GraphError::InvalidDamping(damping));
        }

        let nodes = self.sorted_nodes();
        let n = nodes.len();
        if n == 0 {
            return Ok(Vec::new());
        }
        let position: HashMap<NodeIndex, usize> = nodes
            .iter()
            .enumerate()
            .map(|(pos, (idx, _))| (*idx, pos))
            .collect();

        // Arestas válidas em ordem canônica (origem, destino, id): a soma em ponto flutuante
        // passa a não depender da ordem de inserção.
        let mut edges: Vec<(usize, usize, f64, Uuid)> = self
            .graph
            .edge_references()
            .filter_map(|e| {
                let weight = if weighted {
                    e.weight().relationship.weight
                } else {
                    1.0
                };
                if !(weight.is_finite() && weight > 0.0) {
                    return None;
                }
                let src = *position.get(&e.source())?;
                let dst = *position.get(&e.target())?;
                Some((src, dst, weight, e.weight().relationship.id))
            })
            .collect();
        edges.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.3.cmp(&b.3))
        });

        // Lista de adjacência com arestas paralelas fundidas (peso somado) e peso total de saída.
        let mut adjacency: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
        for (src, dst, weight, _) in edges {
            let Some(list) = adjacency.get_mut(src) else {
                continue;
            };
            match list.last_mut() {
                Some((last_dst, acc)) if *last_dst == dst => *acc += weight,
                _ => list.push((dst, weight)),
            }
        }
        let out_weight: Vec<f64> = adjacency
            .iter()
            .map(|list| list.iter().map(|(_, w)| w).sum::<f64>())
            .collect();
        let dangling: Vec<bool> = out_weight
            .iter()
            .map(|w| !(w.is_finite() && *w > 0.0))
            .collect();

        let nf = n as f64;
        let mut rank = vec![1.0 / nf; n];
        for _ in 0..iterations {
            let dangling_mass: f64 = rank
                .iter()
                .zip(&dangling)
                .filter(|(_, is_dangling)| **is_dangling)
                .map(|(r, _)| r)
                .sum();
            let base = (1.0 - damping) / nf + damping * dangling_mass / nf;
            let mut next = vec![base; n];
            for (((list, &r), &total), &is_dangling) in
                adjacency.iter().zip(&rank).zip(&out_weight).zip(&dangling)
            {
                if is_dangling {
                    continue;
                }
                let share = damping * r / total;
                for &(dst, weight) in list {
                    if let Some(slot) = next.get_mut(dst) {
                        *slot += share * weight;
                    }
                }
            }
            rank = next;
        }

        let mut ranked: Vec<RankedEntity<'_>> = nodes
            .iter()
            .zip(rank)
            .map(|((_, entity), score)| RankedEntity { entity, score })
            .collect();
        ranked.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| entity_order(a.entity, b.entity))
        });
        Ok(ranked)
    }

    /// Entidades de um dado tipo, ordenadas por `(name, id)`. Vazio se não há nenhuma.
    #[must_use]
    pub fn entities_by_type(&self, entity_type: EntityType) -> Vec<&Entity> {
        let mut entities: Vec<&Entity> = self
            .graph
            .node_references()
            .map(|(_, n)| &n.entity)
            .filter(|e| e.entity_type == entity_type)
            .collect();
        entities.sort_by(|a, b| entity_order(a, b));
        entities
    }

    /// Contagens agregadas (nós, arestas, isolados, por tipo). Ver [`GraphStats`].
    #[must_use]
    pub fn stats(&self) -> GraphStats {
        let mut by_type: HashMap<EntityType, usize> = HashMap::new();
        let mut isolated_count = 0;
        for (idx, node) in self.graph.node_references() {
            *by_type.entry(node.entity.entity_type).or_default() += 1;
            let has_edge = self
                .graph
                .edges_directed(idx, Direction::Outgoing)
                .next()
                .is_some()
                || self
                    .graph
                    .edges_directed(idx, Direction::Incoming)
                    .next()
                    .is_some();
            if !has_edge {
                isolated_count += 1;
            }
        }
        let mut entities_by_type: Vec<(EntityType, usize)> = by_type.into_iter().collect();
        entities_by_type.sort_by_key(|(t, _)| t.as_str());
        GraphStats {
            entity_count: self.graph.node_count(),
            relationship_count: self.graph.edge_count(),
            isolated_count,
            entities_by_type,
        }
    }

    /// Subgrafo induzido por todas as entidades de `entity_type` (ver [`Subgraph`]).
    #[must_use]
    pub fn subgraph_by_type(&self, entity_type: EntityType) -> Subgraph<'_> {
        let selected: HashSet<NodeIndex> = self
            .graph
            .node_references()
            .filter(|(_, n)| n.entity.entity_type == entity_type)
            .map(|(idx, _)| idx)
            .collect();
        self.build_subgraph(&selected)
    }

    /// Subgrafo induzido pelas entidades em `ids` (duplicatas são ignoradas; a ordem dos `ids`
    /// não importa). Ver [`Subgraph`].
    ///
    /// # Errors
    ///
    /// [`GraphError::EntityNotFound`] com o primeiro `id` (na ordem dada) ausente do cache.
    pub fn induced_subgraph(&self, ids: &[Uuid]) -> Result<Subgraph<'_>, GraphError> {
        let mut selected = HashSet::new();
        for id in ids {
            let idx = self
                .node_map
                .get(id)
                .ok_or(GraphError::EntityNotFound(*id))?;
            selected.insert(*idx);
        }
        Ok(self.build_subgraph(&selected))
    }

    // ------------------------------------------------------------------
    // Internos
    // ------------------------------------------------------------------

    /// Nós em ordem canônica `(name, id)`.
    fn sorted_nodes(&self) -> Vec<(NodeIndex, &Entity)> {
        let mut nodes: Vec<(NodeIndex, &Entity)> = self
            .graph
            .node_references()
            .map(|(idx, n)| (idx, &n.entity))
            .collect();
        nodes.sort_by(|a, b| entity_order(a.1, b.1));
        nodes
    }

    fn build_subgraph(&self, selected: &HashSet<NodeIndex>) -> Subgraph<'_> {
        let mut entities: Vec<&Entity> = selected
            .iter()
            .filter_map(|&idx| self.graph.node_weight(idx))
            .map(|n| &n.entity)
            .collect();
        entities.sort_by(|a, b| entity_order(a, b));

        let mut relationships: Vec<&Relationship> = self
            .graph
            .edge_references()
            .filter(|e| selected.contains(&e.source()) && selected.contains(&e.target()))
            .map(|e| &e.weight().relationship)
            .collect();
        relationships.sort_by_key(|r| r.id);

        Subgraph {
            entities,
            relationships,
        }
    }

    /// Indexa (upsert por `id`) uma entidade no grafo em memória.
    fn index_entity(&mut self, entity: Entity) {
        if let Some(&idx) = self.node_map.get(&entity.id)
            && let Some(node) = self.graph.node_weight_mut(idx)
        {
            node.entity = entity;
            return;
        }
        let id = entity.id;
        let idx = self.graph.add_node(NodeData { entity });
        self.node_map.insert(id, idx);
    }

    /// Indexa (upsert por `id`) um relacionamento no grafo em memória.
    fn index_relationship(&mut self, relationship: Relationship) {
        // Mesma `id` = mesma linha no SQLite (ON CONFLICT(id)): substitui a aresta anterior,
        // inclusive se as pontas mudaram.
        self.evict_relationship(relationship.id);

        let source_idx = self.node_map.get(&relationship.source_id).copied();
        let target_idx = self.node_map.get(&relationship.target_id).copied();
        if let (Some(source), Some(target)) = (source_idx, target_idx) {
            let id = relationship.id;
            let edge = self
                .graph
                .add_edge(source, target, EdgeData { relationship });
            self.edge_map.insert(id, edge);
        }
    }

    /// Remove uma aresta do cache. Retorna `true` se existia.
    fn evict_relationship(&mut self, id: Uuid) -> bool {
        match self.edge_map.remove(&id) {
            Some(edge) => self.graph.remove_edge(edge).is_some(),
            None => false,
        }
    }

    /// Remove um nó e suas arestas incidentes do cache. Retorna `true` se existia.
    fn evict_entity(&mut self, id: Uuid) -> bool {
        let Some(idx) = self.node_map.remove(&id) else {
            return false;
        };
        let incident: Vec<Uuid> = self
            .graph
            .edges_directed(idx, Direction::Outgoing)
            .chain(self.graph.edges_directed(idx, Direction::Incoming))
            .map(|e| e.weight().relationship.id)
            .collect();
        for rel_id in incident {
            self.edge_map.remove(&rel_id);
        }
        self.graph.remove_node(idx).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_store() -> GraphStore {
        GraphStore::open_in_memory().unwrap()
    }

    #[test]
    fn graph_add_entity_and_get() {
        let store = temp_store();
        let mut graph = KnowledgeGraph::new(store);

        let entity = Entity {
            id: Uuid::new_v4(),
            name: "Test".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: Some("desc".to_owned()),
            properties: Default::default(),
        };
        let entity_id = entity.id;
        graph.add_entity(entity).unwrap();

        let loaded = graph.get_entity(entity_id).unwrap();
        assert_eq!(loaded.name, "Test");
        assert_eq!(loaded.entity_type, crate::models::EntityType::Concept);
    }

    #[test]
    fn graph_load_empty_store() {
        let store = temp_store();
        let mut graph = KnowledgeGraph::new(store);
        graph.load().unwrap();

        assert!(graph.get_all_entities().is_empty());
    }

    #[test]
    fn graph_load_persists_entities_and_relationships() {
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
    fn graph_get_neighbors_deterministic() {
        let store = temp_store();
        let mut graph = KnowledgeGraph::new(store);

        let a = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let b = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let c = Entity {
            id: Uuid::new_v4(),
            name: "C".to_owned(),
            entity_type: crate::models::EntityType::Concept,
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
    fn graph_find_path_directed_bfs() {
        let store = temp_store();
        let mut graph = KnowledgeGraph::new(store);

        let a = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let b = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let c = Entity {
            id: Uuid::new_v4(),
            name: "C".to_owned(),
            entity_type: crate::models::EntityType::Concept,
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
    fn graph_parallel_edges_preserved() {
        let store = temp_store();
        let mut graph = KnowledgeGraph::new(store);

        let a = Entity {
            id: Uuid::new_v4(),
            name: "A".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        let b = Entity {
            id: Uuid::new_v4(),
            name: "B".to_owned(),
            entity_type: crate::models::EntityType::Concept,
            description: None,
            properties: Default::default(),
        };
        graph.add_entity(a.clone()).unwrap();
        graph.add_entity(b.clone()).unwrap();

        // Add two parallel edges
        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: a.id,
                target_id: b.id,
                relationship_type: "relates_to".to_owned(),
                weight: 1.0,
                properties: Default::default(),
                evidence: Some("first".to_owned()),
            })
            .unwrap();
        graph
            .add_relationship(Relationship {
                id: Uuid::new_v4(),
                source_id: a.id,
                target_id: b.id,
                relationship_type: "relates_to".to_owned(),
                weight: 0.5,
                properties: Default::default(),
                evidence: Some("second".to_owned()),
            })
            .unwrap();

        // Both edges should exist in the graph
        let edges: Vec<_> = graph
            .graph
            .edges_connecting(graph.node_map[&a.id], graph.node_map[&b.id])
            .collect();
        assert_eq!(edges.len(), 2, "parallel edges preserved in memory graph");
        assert_eq!(
            graph.edge_map.len(),
            2,
            "índice de arestas por id em sincronia"
        );
    }
}
