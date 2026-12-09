//! Exportadores de memória portáteis a partir de **projeção pura** do event log.
//!
//! - **Sem I/O**, **sem relógio**, **sem LLM** em nenhum exportador.
//! - Ordenação estável via `BTreeMap` (chaves e achados).
//! - Hash SHA-256 canônico (JCS) da projeção para idempotência de escrita.
//! - Três exportadores nativos:
//!   - [`OkfExporter`] — bundle OKF v0.3 (`okf_version: "0.3"`, `type` obrigatório, `verified` com tiers).
//!   - [`SkillExporter`] — `SKILL.md` portável (padrão Agent Skills).
//!   - [`BriefExporter`] — resumo **< 9 000** chars (UTF-8/linha-safe) para `SessionStart` do Claude Code.
//! - Escrita atômica (`tmp + sync_all + rename`) com **skip se hash inalterado**.
//! - Contrato de hook externo (`HookInput`/`HookDecision`) em **exec-form** (sem shell), `envAllowlist`.

mod atomic_write;
mod brief;
mod hook;
mod okf;
mod projection;
mod skill;
mod types;

pub use atomic_write::{AtomicWriteError, write_atomic_if_changed};
pub use brief::BriefExporter;
pub use hook::{HookDecision, HookInput, HookOutput};
pub use okf::OkfExporter;
pub use projection::project;
pub use skill::SkillExporter;
pub use types::SessionProjection;
pub use types::{
    ExportError, Finding, IterationSnapshot, MemoryExporter, RenderedFile, VerificationEntry,
};

/// Hash SHA-256 canônico (JCS) da projeção, usado como chave de idempotência de escrita.
/// 16 bytes = 32 chars hex.
#[must_use]
pub fn projection_sha256(proj: &SessionProjection) -> String {
    #[allow(clippy::unwrap_used)]
    let canonical = serde_json::to_vec(proj).unwrap();
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"kit-memory-export\0projection\0");
    hasher.update(&canonical);
    let digest = hasher.finalize();
    digest
        .iter()
        .take(16)
        .fold(String::with_capacity(32), |mut acc, byte| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{byte:02x}");
            acc
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample_projection() -> SessionProjection {
        let mut findings = BTreeMap::new();
        findings.insert(
            "finding-1".to_owned(),
            Finding {
                rank: 1,
                first_seen_seq: 10,
                question: "Como ranquear FTS5?".to_owned(),
                answer: "Use bm25().".to_owned(),
                confidence: "high".to_owned(),
                citations: vec!["s-1".to_owned()],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec!["Testar pesos".to_owned()],
            },
        );

        SessionProjection {
            session_id: "sess-abc123".to_owned(),
            iteration: 2,
            is_final: false,
            started_at: chrono::DateTime::parse_from_rfc3339("2026-12-09T14:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
            completed_at: chrono::DateTime::parse_from_rfc3339("2026-12-09T14:32:10Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
            upto_seq: 241,
            question: "Como ranquear FTS5?".to_owned(),
            findings,
            sources: BTreeMap::new(),
            verifications: vec![VerificationEntry {
                by: "process:chieko-citation-check".to_owned(),
                at: chrono::DateTime::parse_from_rfc3339("2026-12-09T14:32:40Z")
                    .unwrap()
                    .with_timezone(&chrono::Utc),
            }],
            snapshot_sha256: String::new(), // será preenchido pelo project()
        }
    }

    #[test]
    fn projection_sha256_is_stable() {
        let proj = sample_projection();
        let h1 = projection_sha256(&proj);
        let h2 = projection_sha256(&proj);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 32);
    }

    #[test]
    fn projection_sha256_changes_with_content() {
        let mut proj = sample_projection();
        let h1 = projection_sha256(&proj);
        proj.question = "Outra pergunta".to_owned();
        let h2 = projection_sha256(&proj);
        assert_ne!(h1, h2);
    }

    #[test]
    fn btree_ordering_is_stable() {
        let mut proj = sample_projection();
        proj.findings.insert(
            "finding-0".to_owned(),
            Finding {
                rank: 0,
                first_seen_seq: 5,
                question: "Pergunta anterior".to_owned(),
                answer: "Resposta".to_owned(),
                confidence: "medium".to_owned(),
                citations: vec![],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec![],
            },
        );
        let h1 = projection_sha256(&proj);
        // Recriar com ordem diferente de inserção
        let mut proj2 = sample_projection();
        proj2.findings.insert(
            "finding-0".to_owned(),
            Finding {
                rank: 0,
                first_seen_seq: 5,
                question: "Pergunta anterior".to_owned(),
                answer: "Resposta".to_owned(),
                confidence: "medium".to_owned(),
                citations: vec![],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec![],
            },
        );
        let h2 = projection_sha256(&proj2);
        assert_eq!(h1, h2, "BTreeMap garante ordem estável por chave");
    }
}
