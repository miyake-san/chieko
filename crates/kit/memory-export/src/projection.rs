//! Projeção pura do event log para `SessionProjection`.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::projection_sha256;
use crate::types::{Finding, SessionProjection, SourceRef, VerificationEntry};

/// Evento do log de pesquisa (subconjunto mínimo para projeção).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResearchEvent {
    Started {
        session_id: String,
        question: String,
        at: DateTime<Utc>,
    },
    IterationCompleted {
        iteration: u32,
        is_final: bool,
        at: DateTime<Utc>,
        upto_seq: u64,
        findings: Vec<FindingEvent>,
        sources: Vec<SourceEvent>,
        verifications: Vec<VerificationEntry>,
    },
    // Outros eventos (Search, Fetch, etc.) são ignorados pela projeção
    #[serde(other)]
    Other,
}

/// Achado vindo do evento (pode ser síntese incremental).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct FindingEvent {
    pub key: String, // ex.: "finding-1"
    pub rank: u32,
    pub first_seen_seq: u64,
    pub question: String,
    pub answer: String,
    pub confidence: String,
    pub citations: Vec<String>,
    pub gaps: Vec<String>,
    pub decisions: Vec<String>,
    pub next_steps: Vec<String>,
}

/// Fonte vinda do evento.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct SourceEvent {
    pub id: String,
    pub resource: String,
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub usage_count: Option<u32>,
    #[serde(default)]
    pub last_modified: Option<DateTime<Utc>>,
    #[serde(default)]
    pub usage_window: Option<String>,
    #[serde(rename = "x-chieko-sha256", default)]
    pub sha256: Option<String>,
    #[serde(rename = "x-chieko-fetched-at", default)]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// Projetar eventos até `upto_seq` para `SessionProjection`.
///
/// - Pure function: sem I/O, sem relógio, sem aleatoriedade.
/// - Ordem estável via `BTreeMap` (chaves lexicográficas).
/// - Achados acumulados: mantém o melhor `rank` por chave; `first_seen_seq` é o mínimo.
/// - Verificações acumuladas: ordenadas por `at`.
/// - Preenche `snapshot_sha256` no final.
pub fn project(events: &[(u64, Value)], upto_seq: u64) -> SessionProjection {
    let mut session_id = String::new();
    let mut question = String::new();
    let mut started_at = DateTime::<Utc>::MIN_UTC;
    let mut completed_at = DateTime::<Utc>::MIN_UTC;
    let mut iteration = 0u32;
    let mut is_final = false;
    let mut findings: BTreeMap<String, Finding> = BTreeMap::new();
    let mut sources: BTreeMap<String, SourceRef> = BTreeMap::new();
    let mut verifications: Vec<VerificationEntry> = Vec::new();

    for (seq, raw) in events {
        if *seq > upto_seq {
            break;
        }

        // Tentar desserializar como ResearchEvent
        if let Ok(event) = serde_json::from_value::<ResearchEvent>(raw.clone()) {
            match event {
                ResearchEvent::Started {
                    session_id: sid,
                    question: q,
                    at,
                } => {
                    if session_id.is_empty() {
                        session_id = sid;
                        question = q;
                        started_at = at;
                    }
                }
                ResearchEvent::IterationCompleted {
                    iteration: iter,
                    is_final: final_flag,
                    at,
                    upto_seq: _,
                    findings: iter_findings,
                    sources: iter_sources,
                    verifications: iter_verifications,
                } => {
                    iteration = iter;
                    is_final = final_flag;
                    completed_at = at;

                    // Acumular achados: manter o melhor rank (menor) por chave
                    for fe in iter_findings {
                        let finding = Finding {
                            rank: fe.rank,
                            first_seen_seq: fe.first_seen_seq,
                            question: fe.question,
                            answer: fe.answer,
                            confidence: fe.confidence,
                            citations: fe.citations,
                            gaps: fe.gaps,
                            decisions: fe.decisions,
                            next_steps: fe.next_steps,
                        };
                        findings
                            .entry(fe.key)
                            .and_modify(|existing| {
                                if finding.rank < existing.rank
                                    || (finding.rank == existing.rank
                                        && finding.first_seen_seq < existing.first_seen_seq)
                                {
                                    *existing = finding.clone();
                                }
                            })
                            .or_insert(finding);
                    }

                    // Acumular fontes
                    for se in iter_sources {
                        let src = SourceRef {
                            resource: se.resource,
                            title: se.title,
                            author: se.author,
                            usage_count: se.usage_count,
                            last_modified: se.last_modified,
                            usage_window: se.usage_window,
                            sha256: se.sha256,
                            fetched_at: se.fetched_at,
                        };
                        sources.insert(se.id, src);
                    }

                    // Acumular verificações (ordenar por `at` depois)
                    verifications.extend(iter_verifications);
                }
                ResearchEvent::Other => {}
            }
        }
    }

    // Ordenar verificações por timestamp
    verifications.sort_by_key(|a| a.at);

    let mut proj = SessionProjection {
        session_id,
        iteration,
        is_final,
        started_at,
        completed_at,
        upto_seq,
        question,
        findings,
        sources,
        verifications,
        snapshot_sha256: String::new(),
    };

    // Calcular hash canônico
    proj.snapshot_sha256 = projection_sha256(&proj);
    proj
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn project_basic_session() {
        let events = vec![
            (
                1,
                json!({
                    "type": "started",
                    "session_id": "sess-123",
                    "question": "Como ranquear FTS5?",
                    "at": "2026-12-09T14:00:00Z"
                }),
            ),
            (
                2,
                json!({
                    "type": "iteration_completed",
                    "iteration": 1,
                    "is_final": false,
                    "at": "2026-12-09T14:30:00Z",
                    "upto_seq": 100,
                    "findings": [{
                        "key": "finding-1",
                        "rank": 1,
                        "first_seen_seq": 10,
                        "question": "Como ranquear?",
                        "answer": "Use bm25()",
                        "confidence": "high",
                        "citations": ["s-1"],
                        "gaps": [],
                        "decisions": [],
                        "next_steps": ["Testar pesos"]
                    }],
                    "sources": [{
                        "id": "s-1",
                        "resource": "https://sqlite.org/fts5.html",
                        "title": "SQLite FTS5",
                        "author": null,
                        "usage_count": 1,
                        "last_modified": null,
                        "usage_window": null,
                        "x-chieko-sha256": "abc123",
                        "x-chieko-fetched-at": "2026-12-09T14:20:00Z"
                    }],
                    "verifications": [{
                        "by": "process:test",
                        "at": "2026-12-09T14:30:05Z"
                    }]
                }),
            ),
        ];

        let proj = project(&events, 100);

        assert_eq!(proj.session_id, "sess-123");
        assert_eq!(proj.iteration, 1);
        assert!(!proj.is_final);
        assert_eq!(proj.question, "Como ranquear FTS5?");
        assert_eq!(proj.findings.len(), 1);
        assert_eq!(proj.sources.len(), 1);
        assert_eq!(proj.verifications.len(), 1);
        assert_eq!(proj.snapshot_sha256.len(), 32);
    }

    #[test]
    fn project_accumulates_findings_across_iterations() {
        let events = vec![
            (
                1,
                json!({
                    "type": "started",
                    "session_id": "sess-123",
                    "question": "Q",
                    "at": "2026-12-09T14:00:00Z"
                }),
            ),
            (
                10,
                json!({
                    "type": "iteration_completed",
                    "iteration": 1,
                    "is_final": false,
                    "at": "2026-12-09T14:30:00Z",
                    "upto_seq": 100,
                    "findings": [{
                        "key": "f-1",
                        "rank": 2,
                        "first_seen_seq": 5,
                        "question": "Q",
                        "answer": "A1",
                        "confidence": "medium",
                        "citations": [],
                        "gaps": [],
                        "decisions": [],
                        "next_steps": []
                    }],
                    "sources": [],
                    "verifications": []
                }),
            ),
            (
                20,
                json!({
                    "type": "iteration_completed",
                    "iteration": 2,
                    "is_final": false,
                    "at": "2026-12-09T15:00:00Z",
                    "upto_seq": 200,
                    "findings": [{
                        "key": "f-1",
                        "rank": 1,
                        "first_seen_seq": 15,
                        "question": "Q",
                        "answer": "A1 melhorado",
                        "confidence": "high",
                        "citations": [],
                        "gaps": [],
                        "decisions": [],
                        "next_steps": []
                    }, {
                        "key": "f-2",
                        "rank": 2,
                        "first_seen_seq": 18,
                        "question": "Q2",
                        "answer": "A2",
                        "confidence": "high",
                        "citations": [],
                        "gaps": [],
                        "decisions": [],
                        "next_steps": []
                    }],
                    "sources": [],
                    "verifications": []
                }),
            ),
        ];

        let proj = project(&events, 200);

        assert_eq!(proj.iteration, 2);
        assert_eq!(proj.findings.len(), 2);
        // f-1 deve ter o melhor rank (1) da iteração 2
        assert_eq!(proj.findings["f-1"].rank, 1);
        assert_eq!(proj.findings["f-1"].answer, "A1 melhorado");
        assert_eq!(proj.findings["f-2"].rank, 2);
    }

    #[test]
    fn project_verifications_sorted_by_at() {
        let events = vec![
            (
                1,
                json!({
                    "type": "started",
                    "session_id": "sess",
                    "question": "Q",
                    "at": "2026-12-09T14:00:00Z"
                }),
            ),
            (
                10,
                json!({
                    "type": "iteration_completed",
                    "iteration": 1,
                    "is_final": false,
                    "at": "2026-12-09T14:30:00Z",
                    "upto_seq": 100,
                    "findings": [],
                    "sources": [],
                    "verifications": [{
                        "by": "process:second",
                        "at": "2026-12-09T14:30:10Z"
                    }, {
                        "by": "process:first",
                        "at": "2026-12-09T14:30:05Z"
                    }]
                }),
            ),
        ];

        let proj = project(&events, 100);
        assert_eq!(proj.verifications.len(), 2);
        assert_eq!(proj.verifications[0].by, "process:first");
        assert_eq!(proj.verifications[1].by, "process:second");
    }

    #[test]
    fn project_snapshot_sha256_is_deterministic() {
        let events = vec![
            (
                1,
                json!({
                    "type": "started",
                    "session_id": "sess",
                    "question": "Q",
                    "at": "2026-12-09T14:00:00Z"
                }),
            ),
            (
                10,
                json!({
                    "type": "iteration_completed",
                    "iteration": 1,
                    "is_final": false,
                    "at": "2026-12-09T14:30:00Z",
                    "upto_seq": 100,
                    "findings": [],
                    "sources": [],
                    "verifications": []
                }),
            ),
        ];

        let proj1 = project(&events, 100);
        let proj2 = project(&events, 100);
        assert_eq!(proj1.snapshot_sha256, proj2.snapshot_sha256);
    }

    #[test]
    fn project_ignores_events_after_upto_seq() {
        let events = vec![
            (
                1,
                json!({
                    "type": "started",
                    "session_id": "sess",
                    "question": "Q",
                    "at": "2026-12-09T14:00:00Z"
                }),
            ),
            (
                10,
                json!({
                    "type": "iteration_completed",
                    "iteration": 1,
                    "is_final": false,
                    "at": "2026-12-09T14:30:00Z",
                    "upto_seq": 100,
                    "findings": [],
                    "sources": [],
                    "verifications": []
                }),
            ),
            (
                110,
                json!({
                    "type": "iteration_completed",
                    "iteration": 2,
                    "is_final": false,
                    "at": "2026-12-09T15:00:00Z",
                    "upto_seq": 200,
                    "findings": [],
                    "sources": [],
                    "verifications": []
                }),
            ),
        ];

        let proj = project(&events, 100);
        assert_eq!(proj.iteration, 1);
        assert_eq!(proj.upto_seq, 100);
    }
}
