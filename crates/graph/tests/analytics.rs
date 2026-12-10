//! Testes determinísticos dos analytics de `KnowledgeGraph` (hubs, `PageRank`, filtros por tipo,
//! subgrafos, upsert/remoção) e da persistência/recarga completa via `GraphStore`.
//!
//! IDs são fixos (`Uuid::from_u128`) para que desempates por `id` sejam reproduzíveis.
#![allow(clippy::unwrap_used, clippy::float_cmp)]

use chieko_knowledge_graph::{
    DegreeMetric, Entity, EntityType, GraphError, GraphStats, GraphStore, KnowledgeGraph,
    RankedEntity, Relationship,
};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn kg() -> KnowledgeGraph {
    KnowledgeGraph::new(GraphStore::open_in_memory().unwrap())
}

fn ent(n: u128, name: &str) -> Entity {
    Entity::with_id(Uuid::from_u128(n), name, EntityType::Concept)
}

fn typed(n: u128, name: &str, t: EntityType) -> Entity {
    Entity::with_id(Uuid::from_u128(n), name, t)
}

fn rel(n: u128, src: &Entity, dst: &Entity, weight: f64) -> Relationship {
    let mut r = Relationship::with_id(Uuid::from_u128(n), src.id, dst.id, "relates_to");
    r.weight = weight;
    r
}

fn add_all(g: &mut KnowledgeGraph, entities: &[&Entity], rels: &[&Relationship]) {
    for e in entities {
        g.add_entity((*e).clone()).unwrap();
    }
    for r in rels {
        g.add_relationship((*r).clone()).unwrap();
    }
}

fn score_of(ranks: &[RankedEntity<'_>], name: &str) -> f64 {
    ranks.iter().find(|r| r.entity.name == name).unwrap().score
}

fn total_score(ranks: &[RankedEntity<'_>]) -> f64 {
    ranks.iter().map(|r| r.score).sum()
}

fn rank_names<'a>(ranks: &[RankedEntity<'a>]) -> Vec<&'a str> {
    ranks.iter().map(|r| r.entity.name.as_str()).collect()
}

// ---------------------------------------------------------------------------
// hubs
// ---------------------------------------------------------------------------

#[test]
fn hubs_rank_by_total_degree_counting_parallel_edges() {
    let (a, b, c, d) = (ent(1, "A"), ent(2, "B"), ent(3, "C"), ent(4, "D"));
    let (r1, r2, r3) = (
        rel(10, &a, &b, 1.0),
        rel(11, &a, &b, 1.0),
        rel(12, &a, &c, 1.0),
    );
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c, &d], &[&r1, &r2, &r3]);

    let hubs = g.hubs(10);
    let summary: Vec<_> = hubs
        .iter()
        .map(|h| {
            (
                h.entity.name.as_str(),
                h.in_degree,
                h.out_degree,
                h.total_degree(),
            )
        })
        .collect();
    // A: 3 saídas (2 paralelas p/ B + 1 p/ C); B: 2 entradas paralelas; C: 1; D isolado omitido.
    assert_eq!(
        summary,
        vec![("A", 0, 3, 3), ("B", 2, 0, 2), ("C", 1, 0, 1)]
    );
}

#[test]
fn hubs_ties_break_by_name_then_id_regardless_of_insertion_order() {
    // Dois "X" homônimos (ids 1 e 2), um "Y" e o centro "Z"; todos ligam em Z (grau 1 cada).
    let (x1, x2, y, z) = (ent(1, "X"), ent(2, "X"), ent(3, "Y"), ent(4, "Z"));
    let (r_x2, r_x1, r_y) = (
        rel(10, &x2, &z, 1.0),
        rel(11, &x1, &z, 1.0),
        rel(12, &y, &z, 1.0),
    );
    let mut g = kg();
    // Inserção deliberadamente fora da ordem canônica.
    add_all(&mut g, &[&z, &y, &x2, &x1], &[&r_x2, &r_x1, &r_y]);

    let order: Vec<(String, Uuid)> = g
        .hubs(10)
        .iter()
        .map(|h| (h.entity.name.clone(), h.entity.id))
        .collect();
    assert_eq!(
        order,
        vec![
            ("Z".to_owned(), z.id), // grau 3
            ("X".to_owned(), x1.id),
            ("X".to_owned(), x2.id), // mesmo name: desempata por id
            ("Y".to_owned(), y.id),
        ]
    );
}

#[test]
fn hubs_by_in_out_and_total_metrics() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (r1, r2, r3) = (
        rel(10, &a, &b, 1.0),
        rel(11, &a, &c, 1.0),
        rel(12, &c, &b, 1.0),
    );
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &[&r1, &r2, &r3]);

    let names = |metric| -> Vec<(String, usize)> {
        g.hubs_by(metric, 10)
            .iter()
            .map(|h| (h.entity.name.clone(), h.degree(metric)))
            .collect()
    };
    // Entrada: B=2, C=1 (A tem 0 e é omitido).
    assert_eq!(
        names(DegreeMetric::In),
        vec![("B".into(), 2), ("C".into(), 1)]
    );
    // Saída: A=2, C=1 (B tem 0 e é omitido).
    assert_eq!(
        names(DegreeMetric::Out),
        vec![("A".into(), 2), ("C".into(), 1)]
    );
    // Total: A=2, B=2, C=2 → empate total, desempate por nome.
    assert_eq!(
        names(DegreeMetric::Total),
        vec![("A".into(), 2), ("B".into(), 2), ("C".into(), 2)]
    );
    // `hubs(n)` == `hubs_by(Total, n)`.
    assert_eq!(g.hubs(10), g.hubs_by(DegreeMetric::Total, 10));
    assert_eq!(DegreeMetric::default(), DegreeMetric::Total);
}

#[test]
fn hubs_limit_zero_truncation_and_empty_graph() {
    let mut g = kg();
    assert!(g.hubs(5).is_empty(), "grafo vazio");

    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (r1, r2) = (rel(10, &a, &b, 1.0), rel(11, &a, &c, 1.0));
    add_all(&mut g, &[&a, &b, &c], &[&r1, &r2]);

    assert!(g.hubs(0).is_empty());
    let top1 = g.hubs(1);
    assert_eq!(top1.len(), 1);
    assert_eq!(top1[0].entity.name, "A");
    assert_eq!(g.hubs(usize::MAX).len(), 3);
}

#[test]
fn hubs_self_loop_counts_in_and_out() {
    let a = ent(1, "A");
    let loop_edge = rel(10, &a, &a, 1.0);
    let mut g = kg();
    add_all(&mut g, &[&a], &[&loop_edge]);

    let hubs = g.hubs(10);
    assert_eq!(hubs.len(), 1);
    assert_eq!((hubs[0].in_degree, hubs[0].out_degree), (1, 1));
    assert_eq!(hubs[0].total_degree(), 2);
}

#[test]
fn hubs_do_not_depend_on_insertion_order() {
    let ents = [ent(1, "A"), ent(2, "B"), ent(3, "C"), ent(4, "D")];
    let rels = [
        rel(10, &ents[0], &ents[1], 1.0),
        rel(11, &ents[0], &ents[2], 1.0),
        rel(12, &ents[3], &ents[2], 1.0),
        rel(13, &ents[1], &ents[2], 1.0),
    ];
    let mut forward = kg();
    add_all(
        &mut forward,
        &ents.iter().collect::<Vec<_>>(),
        &rels.iter().collect::<Vec<_>>(),
    );
    let mut backward = kg();
    add_all(
        &mut backward,
        &ents.iter().rev().collect::<Vec<_>>(),
        &rels.iter().rev().collect::<Vec<_>>(),
    );

    let key = |g: &KnowledgeGraph| -> Vec<(Uuid, usize, usize)> {
        g.hubs(10)
            .iter()
            .map(|h| (h.entity.id, h.in_degree, h.out_degree))
            .collect()
    };
    assert_eq!(key(&forward), key(&backward));
}

// ---------------------------------------------------------------------------
// pagerank
// ---------------------------------------------------------------------------

#[test]
fn pagerank_empty_graph_is_ok_and_empty() {
    let g = kg();
    assert!(g.pagerank(0.85, 20).unwrap().is_empty());
    assert!(g.pagerank_unweighted(0.85, 20).unwrap().is_empty());
}

#[test]
fn pagerank_rejects_invalid_damping_even_on_empty_graph() {
    let mut populated = kg();
    let a = ent(1, "A");
    add_all(&mut populated, &[&a], &[]);

    for g in [&kg(), &populated] {
        for bad in [
            0.0,
            1.0,
            -0.5,
            1.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let weighted = g.pagerank(bad, 10).unwrap_err();
            assert!(
                matches!(weighted, GraphError::InvalidDamping(v) if v.to_bits() == bad.to_bits()),
                "damping={bad}: {weighted:?}"
            );
            assert!(matches!(
                g.pagerank_unweighted(bad, 10),
                Err(GraphError::InvalidDamping(_))
            ));
        }
    }
    let message = kg().pagerank(1.0, 1).unwrap_err().to_string();
    assert!(message.contains("damping"), "mensagem: {message}");

    // Limites internos aceitos.
    assert!(populated.pagerank(f64::MIN_POSITIVE, 1).is_ok());
    assert!(populated.pagerank(1.0 - f64::EPSILON, 1).is_ok());
}

#[test]
fn pagerank_single_isolated_node_scores_one() {
    let a = ent(1, "A");
    let mut g = kg();
    add_all(&mut g, &[&a], &[]);

    let ranks = g.pagerank(0.85, 30).unwrap();
    assert_eq!(ranks.len(), 1);
    assert!(
        (ranks[0].score - 1.0).abs() < 1e-12,
        "score={}",
        ranks[0].score
    );
}

#[test]
fn pagerank_isolated_nodes_are_uniform_and_ordered_by_name_then_id() {
    let (a2, a1, b) = (ent(2, "A"), ent(1, "A"), ent(3, "B"));
    let mut g = kg();
    add_all(&mut g, &[&b, &a2, &a1], &[]);

    let ranks = g.pagerank(0.85, 25).unwrap();
    for r in &ranks {
        assert!((r.score - 1.0 / 3.0).abs() < 1e-12);
    }
    let order: Vec<Uuid> = ranks.iter().map(|r| r.entity.id).collect();
    assert_eq!(order, vec![a1.id, a2.id, b.id]);
}

#[test]
fn pagerank_matches_closed_form_and_sums_to_one() {
    // A → B, com B pendente. Solução estacionária: rA = 1/(2+d), rB = (1+d)/(2+d).
    let (a, b) = (ent(1, "A"), ent(2, "B"));
    let r = rel(10, &a, &b, 1.0);
    let mut g = kg();
    add_all(&mut g, &[&a, &b], &[&r]);

    let d = 0.85;
    let ranks = g.pagerank(d, 300).unwrap();
    assert!((score_of(&ranks, "A") - 1.0 / (2.0 + d)).abs() < 1e-10);
    assert!((score_of(&ranks, "B") - (1.0 + d) / (2.0 + d)).abs() < 1e-10);
    assert!((total_score(&ranks) - 1.0).abs() < 1e-12);
    assert_eq!(rank_names(&ranks), vec!["B", "A"]);
}

#[test]
fn pagerank_sums_to_one_with_dangling_isolated_and_cycles() {
    let (a, b, c, dd, iso) = (
        ent(1, "A"),
        ent(2, "B"),
        ent(3, "C"),
        ent(4, "D"),
        ent(5, "Iso"),
    );
    let rels = [
        rel(10, &a, &b, 1.0),
        rel(11, &b, &c, 2.0),
        rel(12, &c, &a, 0.5),  // ciclo A→B→C→A
        rel(13, &c, &dd, 1.0), // D é pendente
    ];
    let mut g = kg();
    add_all(
        &mut g,
        &[&a, &b, &c, &dd, &iso],
        &rels.iter().collect::<Vec<_>>(),
    );

    for iterations in [0, 1, 2, 10, 100] {
        for ranks in [
            g.pagerank(0.85, iterations).unwrap(),
            g.pagerank_unweighted(0.85, iterations).unwrap(),
        ] {
            assert_eq!(ranks.len(), 5);
            assert!(
                (total_score(&ranks) - 1.0).abs() < 1e-12,
                "iterations={iterations} soma={}",
                total_score(&ranks)
            );
            assert!(ranks.iter().all(|r| r.score.is_finite() && r.score > 0.0));
            // Ordem não crescente.
            assert!(ranks.windows(2).all(|w| w[0].score >= w[1].score));
        }
    }
}

#[test]
fn pagerank_zero_iterations_is_uniform() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (r1, r2) = (rel(10, &a, &b, 1.0), rel(11, &b, &c, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &[&r1, &r2]);

    let ranks = g.pagerank(0.85, 0).unwrap();
    assert!(ranks.iter().all(|r| (r.score - 1.0 / 3.0).abs() < 1e-15));
    assert_eq!(rank_names(&ranks), vec!["A", "B", "C"]);
}

#[test]
fn pagerank_symmetric_nodes_tie_break_by_name() {
    // A→C, B→C: A e B têm score idêntico (só recebem a parte do `base`).
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (r1, r2) = (rel(10, &a, &c, 1.0), rel(11, &b, &c, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&c, &b, &a], &[&r1, &r2]);

    let ranks = g.pagerank(0.85, 50).unwrap();
    assert_eq!(rank_names(&ranks), vec!["C", "A", "B"]);
    assert_eq!(
        score_of(&ranks, "A").to_bits(),
        score_of(&ranks, "B").to_bits()
    );
}

#[test]
fn pagerank_weighted_uses_weights_and_unweighted_ignores_them() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (to_c, to_b) = (rel(10, &a, &c, 3.0), rel(11, &a, &b, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &[&to_c, &to_b]);

    let weighted = g.pagerank(0.85, 50).unwrap();
    assert!(score_of(&weighted, "C") > score_of(&weighted, "B"));
    assert_eq!(rank_names(&weighted)[0], "C");

    let unweighted = g.pagerank_unweighted(0.85, 50).unwrap();
    assert_eq!(
        score_of(&unweighted, "B").to_bits(),
        score_of(&unweighted, "C").to_bits()
    );
    // Empate → ordem por nome.
    let names = rank_names(&unweighted);
    let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
    assert!(pos("B") < pos("C"));
}

#[test]
fn pagerank_parallel_edges_accumulate() {
    // A→B (duas arestas paralelas) e A→C (uma): B recebe 2/3 da massa de A.
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let rels = [
        rel(10, &a, &b, 1.0),
        rel(11, &a, &b, 1.0),
        rel(12, &a, &c, 1.0),
    ];
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &rels.iter().collect::<Vec<_>>());

    for ranks in [
        g.pagerank(0.85, 50).unwrap(),
        g.pagerank_unweighted(0.85, 50).unwrap(),
    ] {
        assert!(score_of(&ranks, "B") > score_of(&ranks, "C"));
        assert!((total_score(&ranks) - 1.0).abs() < 1e-12);
    }

    // No modo ponderado, duas arestas de peso 1.0 equivalem a uma aresta de peso 2.0 (bit-a-bit).
    let (a2, b2, c2) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let merged = [rel(20, &a2, &b2, 2.0), rel(21, &a2, &c2, 1.0)];
    let mut g2 = kg();
    add_all(
        &mut g2,
        &[&a2, &b2, &c2],
        &merged.iter().collect::<Vec<_>>(),
    );
    let split = g.pagerank(0.85, 50).unwrap();
    let single = g2.pagerank(0.85, 50).unwrap();
    for name in ["A", "B", "C"] {
        assert_eq!(
            score_of(&split, name).to_bits(),
            score_of(&single, name).to_bits()
        );
    }
}

#[test]
fn pagerank_ignores_non_positive_and_non_finite_weights() {
    let (a, b, c, d) = (ent(1, "A"), ent(2, "B"), ent(3, "C"), ent(4, "D"));
    let rels = [
        rel(10, &a, &b, 0.0),
        rel(11, &a, &c, -2.0),
        rel(12, &a, &d, f64::INFINITY),
    ];
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c, &d], &rels.iter().collect::<Vec<_>>());

    // Todas as arestas são inválidas → A pendente → distribuição uniforme.
    let ranks = g.pagerank(0.85, 40).unwrap();
    for r in &ranks {
        assert!(
            (r.score - 0.25).abs() < 1e-12,
            "{}: {}",
            r.entity.name,
            r.score
        );
    }
    // No modo por contagem as mesmas arestas valem 1 cada: B, C, D passam a ganhar de A.
    let counted = g.pagerank_unweighted(0.85, 40).unwrap();
    assert!(score_of(&counted, "B") > score_of(&counted, "A"));
}

#[test]
fn pagerank_overflowing_out_weight_is_treated_as_dangling() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let rels = [rel(10, &a, &b, f64::MAX), rel(11, &a, &c, f64::MAX)];
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &rels.iter().collect::<Vec<_>>());

    let ranks = g.pagerank(0.85, 30).unwrap();
    assert!(ranks.iter().all(|r| r.score.is_finite()));
    assert!((total_score(&ranks) - 1.0).abs() < 1e-12);
}

#[test]
fn pagerank_self_loop_and_dangling_remain_normalised() {
    let (a, b) = (ent(1, "A"), ent(2, "B"));
    let (loop_a, a_to_b) = (rel(10, &a, &a, 1.0), rel(11, &a, &b, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&a, &b], &[&loop_a, &a_to_b]);

    let ranks = g.pagerank(0.85, 100).unwrap();
    assert!((total_score(&ranks) - 1.0).abs() < 1e-12);
    assert!(score_of(&ranks, "B") > 0.0);
}

#[test]
fn pagerank_is_bit_identical_regardless_of_insertion_order() {
    let ents = [
        ent(1, "A"),
        ent(2, "B"),
        ent(3, "C"),
        ent(4, "D"),
        ent(5, "E"),
    ];
    let rels = [
        // Pesos escolhidos para que a soma em ponto flutuante DEPENDA da ordem:
        // (1 + 1) + 1e16 = 1e16 + 2, mas (1e16 + 1) + 1 = 1e16.
        rel(10, &ents[0], &ents[1], 1.0),
        rel(11, &ents[0], &ents[1], 1.0),  // paralela
        rel(12, &ents[0], &ents[1], 1e16), // paralela
        rel(13, &ents[1], &ents[2], 1.7),
        rel(14, &ents[2], &ents[0], 0.9),
        rel(15, &ents[3], &ents[2], 2.5),
        rel(16, &ents[2], &ents[3], 0.7),
    ];
    let mut forward = kg();
    add_all(
        &mut forward,
        &ents.iter().collect::<Vec<_>>(),
        &rels.iter().collect::<Vec<_>>(),
    );
    let mut shuffled = kg();
    let ent_order = [3usize, 0, 4, 2, 1];
    let rel_order = [5usize, 2, 6, 0, 3, 1, 4];
    add_all(
        &mut shuffled,
        &ent_order.iter().map(|&i| &ents[i]).collect::<Vec<_>>(),
        &rel_order.iter().map(|&i| &rels[i]).collect::<Vec<_>>(),
    );

    let bits = |g: &KnowledgeGraph, weighted: bool| -> Vec<(Uuid, u64)> {
        let ranks = if weighted {
            g.pagerank(0.85, 40).unwrap()
        } else {
            g.pagerank_unweighted(0.85, 40).unwrap()
        };
        ranks
            .iter()
            .map(|r| (r.entity.id, r.score.to_bits()))
            .collect()
    };
    assert_eq!(bits(&forward, true), bits(&shuffled, true));
    assert_eq!(bits(&forward, false), bits(&shuffled, false));
    // Chamar duas vezes no mesmo grafo também é estável.
    assert_eq!(bits(&forward, true), bits(&forward, true));
}

// ---------------------------------------------------------------------------
// entities_by_type / stats / subgraph
// ---------------------------------------------------------------------------

#[test]
fn entities_by_type_filters_and_sorts_by_name_then_id() {
    let items = [
        typed(5, "Zed", EntityType::Person),
        typed(2, "Ann", EntityType::Person),
        typed(1, "Ann", EntityType::Person),
        typed(3, "Acme", EntityType::Organization),
        typed(4, "Idea", EntityType::Concept),
    ];
    let mut g = kg();
    add_all(&mut g, &items.iter().collect::<Vec<_>>(), &[]);

    let people: Vec<(String, Uuid)> = g
        .entities_by_type(EntityType::Person)
        .iter()
        .map(|e| (e.name.clone(), e.id))
        .collect();
    assert_eq!(
        people,
        vec![
            ("Ann".to_owned(), Uuid::from_u128(1)),
            ("Ann".to_owned(), Uuid::from_u128(2)),
            ("Zed".to_owned(), Uuid::from_u128(5)),
        ]
    );
    assert_eq!(g.entities_by_type(EntityType::Organization).len(), 1);
    assert!(g.entities_by_type(EntityType::Url).is_empty());
}

#[test]
fn stats_counts_entities_relationships_isolated_and_types() {
    let mut g = kg();
    assert_eq!(
        g.stats(),
        GraphStats {
            entity_count: 0,
            relationship_count: 0,
            isolated_count: 0,
            entities_by_type: Vec::new(),
        }
    );

    let (p1, p2) = (
        typed(1, "P1", EntityType::Person),
        typed(2, "P2", EntityType::Person),
    );
    let (c, iso) = (
        typed(3, "C", EntityType::Concept),
        typed(4, "Iso", EntityType::Concept),
    );
    let rels = [
        rel(10, &p1, &p2, 1.0),
        rel(11, &p1, &p2, 1.0),
        rel(12, &p2, &c, 1.0),
    ];
    add_all(
        &mut g,
        &[&p1, &p2, &c, &iso],
        &rels.iter().collect::<Vec<_>>(),
    );

    let stats = g.stats();
    assert_eq!(stats.entity_count, 4);
    assert_eq!(
        stats.relationship_count, 3,
        "paralelas contam individualmente"
    );
    assert_eq!(stats.isolated_count, 1);
    // Ordenado por `as_str`: "concept" < "person".
    assert_eq!(
        stats.entities_by_type,
        vec![(EntityType::Concept, 2), (EntityType::Person, 2)]
    );
}

#[test]
fn subgraph_by_type_keeps_only_internal_edges() {
    let (p1, p2) = (
        typed(1, "P1", EntityType::Person),
        typed(2, "P2", EntityType::Person),
    );
    let c = typed(3, "C", EntityType::Concept);
    let (p1_p2, p2_p1, p1_c, c_p2) = (
        rel(30, &p1, &p2, 1.0),
        rel(10, &p2, &p1, 1.0),
        rel(20, &p1, &c, 1.0),
        rel(21, &c, &p2, 1.0),
    );
    let mut g = kg();
    add_all(&mut g, &[&c, &p2, &p1], &[&p1_p2, &p2_p1, &p1_c, &c_p2]);

    let sub = g.subgraph_by_type(EntityType::Person);
    assert_eq!(
        sub.entities
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>(),
        vec!["P1", "P2"]
    );
    // Apenas as arestas P1→P2 e P2→P1, ordenadas por id (10 < 30).
    assert_eq!(
        sub.relationships.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![p2_p1.id, p1_p2.id]
    );

    let empty = g.subgraph_by_type(EntityType::Url);
    assert!(empty.entities.is_empty() && empty.relationships.is_empty());
}

#[test]
fn induced_subgraph_dedups_ignores_order_and_reports_unknown_ids() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let (ab, bc) = (rel(10, &a, &b, 1.0), rel(11, &b, &c, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &[&ab, &bc]);

    let one = g.induced_subgraph(&[b.id, a.id, a.id]).unwrap();
    let two = g.induced_subgraph(&[a.id, b.id]).unwrap();
    assert_eq!(one, two);
    assert_eq!(one.entities.len(), 2);
    assert_eq!(one.relationships.len(), 1);
    assert_eq!(one.relationships[0].id, ab.id);

    let missing = Uuid::from_u128(999);
    let err = g
        .induced_subgraph(&[a.id, missing, Uuid::from_u128(1000)])
        .unwrap_err();
    assert!(matches!(err, GraphError::EntityNotFound(id) if id == missing));

    let nothing = g.induced_subgraph(&[]).unwrap();
    assert!(nothing.entities.is_empty() && nothing.relationships.is_empty());
}

// ---------------------------------------------------------------------------
// upsert e remoção (consistência memória ↔ store)
// ---------------------------------------------------------------------------

#[test]
fn re_adding_same_entity_id_updates_instead_of_duplicating() {
    let mut g = kg();
    g.add_entity(typed(1, "Old", EntityType::Concept)).unwrap();
    g.add_entity(typed(1, "New", EntityType::Person)).unwrap();

    assert_eq!(g.get_all_entities().len(), 1);
    assert_eq!(g.stats().entity_count, 1);
    let e = g.get_entity(Uuid::from_u128(1)).unwrap();
    assert_eq!(
        (e.name.as_str(), e.entity_type),
        ("New", EntityType::Person)
    );
    assert_eq!(g.store().count_entities().unwrap(), 1);
    assert!(g.entities_by_type(EntityType::Concept).is_empty());
}

#[test]
fn re_adding_same_relationship_id_updates_weight_and_does_not_duplicate() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let first = rel(10, &a, &b, 1.0);
    let mut moved = rel(10, &a, &c, 5.0); // mesmo id, outra ponta
    moved.evidence = Some("updated".to_owned());
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &[&first]);
    g.add_relationship(moved).unwrap();

    assert_eq!(g.stats().relationship_count, 1);
    assert_eq!(g.store().count_relationships().unwrap(), 1);
    let stored = g.get_relationship(Uuid::from_u128(10)).unwrap();
    assert_eq!((stored.target_id, stored.weight), (c.id, 5.0));
    assert_eq!(stored.evidence.as_deref(), Some("updated"));
    // B deixou de receber a aresta; C passou a receber.
    let hubs: Vec<_> = g
        .hubs_by(DegreeMetric::In, 10)
        .iter()
        .map(|h| h.entity.id)
        .collect();
    assert_eq!(hubs, vec![c.id]);
}

#[test]
fn remove_entity_cascades_in_memory_and_store() {
    let (a, b, c) = (ent(1, "A"), ent(2, "B"), ent(3, "C"));
    let rels = [
        rel(10, &a, &b, 1.0),
        rel(11, &c, &a, 1.0),
        rel(12, &b, &c, 1.0),
    ];
    let mut g = kg();
    add_all(&mut g, &[&a, &b, &c], &rels.iter().collect::<Vec<_>>());

    assert!(g.remove_entity(a.id).unwrap());
    assert!(!g.remove_entity(a.id).unwrap(), "idempotente");
    assert!(!g.has_entity(a.id));
    assert!(g.get_relationship(rels[0].id).is_none());
    assert!(g.get_relationship(rels[1].id).is_none());
    assert!(g.get_relationship(rels[2].id).is_some());
    let stats = g.stats();
    assert_eq!((stats.entity_count, stats.relationship_count), (2, 1));
    assert_eq!(g.store().count_entities().unwrap(), 2);
    assert_eq!(g.store().count_relationships().unwrap(), 1);

    // Recarregar do store dá exatamente o mesmo grafo.
    let before = (g.stats(), g.hubs(10).len());
    g.load().unwrap();
    assert_eq!((g.stats(), g.hubs(10).len()), before);
}

#[test]
fn remove_relationship_only_drops_that_edge() {
    let (a, b) = (ent(1, "A"), ent(2, "B"));
    let (r1, r2) = (rel(10, &a, &b, 1.0), rel(11, &a, &b, 1.0));
    let mut g = kg();
    add_all(&mut g, &[&a, &b], &[&r1, &r2]);

    assert!(g.remove_relationship(r1.id).unwrap());
    assert!(!g.remove_relationship(r1.id).unwrap(), "idempotente");
    assert_eq!(g.stats().relationship_count, 1);
    assert_eq!(g.hubs(10)[0].total_degree(), 1);
    assert_eq!(g.store().count_relationships().unwrap(), 1);
    assert_eq!(g.stats().entity_count, 2);
}

// ---------------------------------------------------------------------------
// persistência e recarga completa
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Snapshot {
    entities: Vec<Entity>,
    relationships: Vec<Relationship>,
    stats: GraphStats,
    hubs: Vec<(Uuid, usize, usize)>,
    pagerank: Vec<(Uuid, u64)>,
    pagerank_unweighted: Vec<(Uuid, u64)>,
}

fn snapshot(g: &KnowledgeGraph) -> Snapshot {
    let mut entities: Vec<Entity> = g.get_all_entities().into_iter().cloned().collect();
    entities.sort_by_key(|e| e.id);
    let bits = |ranks: Vec<RankedEntity<'_>>| -> Vec<(Uuid, u64)> {
        ranks
            .iter()
            .map(|r| (r.entity.id, r.score.to_bits()))
            .collect()
    };
    Snapshot {
        entities,
        relationships: g.get_all_relationships().into_iter().cloned().collect(),
        stats: g.stats(),
        hubs: g
            .hubs(100)
            .iter()
            .map(|h| (h.entity.id, h.in_degree, h.out_degree))
            .collect(),
        pagerank: bits(g.pagerank(0.85, 50).unwrap()),
        pagerank_unweighted: bits(g.pagerank_unweighted(0.85, 50).unwrap()),
    }
}

fn populate_rich_graph(g: &mut KnowledgeGraph) -> Vec<Entity> {
    let mut alice = typed(1, "Alice", EntityType::Person);
    alice.description = Some("Engenheira".to_owned());
    alice
        .properties
        .insert("age".to_owned(), serde_json::json!(30));
    alice
        .properties
        .insert("tags".to_owned(), serde_json::json!(["a", "b"]));
    let bob = typed(2, "Bob", EntityType::Person);
    let acme = typed(3, "Acme", EntityType::Organization);
    let site = typed(4, "https://acme.test", EntityType::Url);
    let lonely = typed(5, "Lonely", EntityType::Concept);
    let ents = vec![alice, bob, acme, site, lonely];
    for e in &ents {
        g.add_entity(e.clone()).unwrap();
    }

    let mut works = rel(10, &ents[0], &ents[2], 2.5);
    works.relationship_type = "works_at".to_owned();
    works.evidence = Some("LinkedIn".to_owned());
    works
        .properties
        .insert("since".to_owned(), serde_json::json!(2020));
    let mut works_again = rel(11, &ents[0], &ents[2], 0.5); // paralela
    works_again.relationship_type = "advises".to_owned();
    let knows = rel(12, &ents[0], &ents[1], 1.0);
    let knows_back = rel(13, &ents[1], &ents[0], 1.0);
    let mentions = rel(14, &ents[2], &ents[3], 1.0);
    let self_ref = rel(15, &ents[3], &ents[3], 1.0);
    for r in [
        &works,
        &works_again,
        &knows,
        &knows_back,
        &mentions,
        &self_ref,
    ] {
        g.add_relationship((*r).clone()).unwrap();
    }
    ents
}

#[test]
fn full_persistence_roundtrip_through_graph_store_file() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("nested").join("graph.db"); // `open` cria o diretório pai

    // 1) Grava e tira o snapshot do grafo original.
    let original = {
        let mut g = KnowledgeGraph::new(GraphStore::open(&db_path).unwrap());
        populate_rich_graph(&mut g);
        snapshot(&g)
    }; // `g` e a conexão são descartados aqui

    assert_eq!(original.stats.entity_count, 5);
    assert_eq!(original.stats.relationship_count, 6);
    assert_eq!(original.stats.isolated_count, 1);

    // 2) Reabre o arquivo, carrega e compara TUDO (inclusive PageRank bit-a-bit).
    let store = GraphStore::open(&db_path).unwrap();
    assert_eq!(store.count_entities().unwrap(), 5);
    assert_eq!(store.count_relationships().unwrap(), 6);
    let mut reloaded = KnowledgeGraph::new(store);
    reloaded.load().unwrap();
    assert_eq!(snapshot(&reloaded), original);
    assert_eq!(
        reloaded
            .get_entity(Uuid::from_u128(1))
            .unwrap()
            .properties
            .get("age"),
        Some(&serde_json::json!(30))
    );
    let works = reloaded.get_relationship(Uuid::from_u128(10)).unwrap();
    assert_eq!(
        (
            works.relationship_type.as_str(),
            works.weight,
            works.evidence.as_deref()
        ),
        ("works_at", 2.5, Some("LinkedIn"))
    );

    // 3) Remoção persiste: remove Bob (cascata em 2 arestas), reabre e confere.
    assert!(reloaded.remove_entity(Uuid::from_u128(2)).unwrap());
    let after_removal = snapshot(&reloaded);
    assert_eq!(after_removal.stats.entity_count, 4);
    assert_eq!(after_removal.stats.relationship_count, 4);
    drop(reloaded);

    let mut third = KnowledgeGraph::new(GraphStore::open(&db_path).unwrap());
    third.load().unwrap();
    assert_eq!(snapshot(&third), after_removal);
}

#[test]
fn load_ignores_dangling_edges_left_by_external_writers() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("graph.db");
    {
        let mut g = KnowledgeGraph::new(GraphStore::open(&db_path).unwrap());
        populate_rich_graph(&mut g);
    }

    // Outro escritor (ex.: `crates/store`, DDL sem FK) apaga uma entidade e deixa arestas órfãs.
    {
        let raw = rusqlite::Connection::open(&db_path).unwrap();
        let removed = raw
            .execute(
                "DELETE FROM graph_entities WHERE id = ?1",
                [Uuid::from_u128(3).to_string()], // Acme: 3 arestas incidentes
            )
            .unwrap();
        assert_eq!(removed, 1);
    }

    let store = GraphStore::open(&db_path).unwrap();
    assert_eq!(
        store.count_relationships().unwrap(),
        6,
        "órfãs continuam no SQLite"
    );
    let mut g = KnowledgeGraph::new(store);
    g.load().unwrap();

    let stats = g.stats();
    assert_eq!(stats.entity_count, 4);
    assert_eq!(
        stats.relationship_count, 3,
        "órfãs não entram no grafo em memória"
    );
    // Analytics seguem válidos.
    assert!((total_score(&g.pagerank(0.85, 30).unwrap()) - 1.0).abs() < 1e-12);
}
