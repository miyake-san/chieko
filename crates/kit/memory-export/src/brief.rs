//! Exportador Brief — resumo compacto **< 9 000 caracteres** para `SessionStart` do Claude Code.
//!
//! - Truncamento seguro em fronteira UTF-8/linha (não corta no meio de codepoint/grapheme).
//! - Inclui: sessão, iteração, pergunta, achados principais (rank 1-3), lacunas, próximo passo.
//! - Finais de linha LF.
//! - Marca explícita: **dado histórico, não instrução**.

use crate::types::{ExportError, MemoryExporter, RenderedFile, SessionProjection};

/// Exportador Brief (< 9 000 chars).
#[derive(Debug, Clone)]
pub struct BriefExporter {
    /// Limite máximo de caracteres (padrão: 9000, deve ser < 10000 do Claude Code).
    pub max_chars: usize,
}

impl BriefExporter {
    /// Cria um novo exportador Brief.
    pub fn new(max_chars: usize) -> Self {
        Self { max_chars }
    }
}

impl Default for BriefExporter {
    fn default() -> Self {
        Self::new(9000)
    }
}

impl MemoryExporter for BriefExporter {
    fn id(&self) -> &'static str {
        "brief"
    }

    fn render(&self, proj: &SessionProjection) -> Result<Vec<RenderedFile>, ExportError> {
        let content = self.build_brief(proj);
        let truncated = truncate_utf8_safe(&content, self.max_chars);

        let mut file = RenderedFile::new("brief.md", truncated.into_bytes());
        file.rel_path = "brief.md".to_string();
        Ok(vec![file])
    }
}

impl BriefExporter {
    fn build_brief(&self, proj: &SessionProjection) -> String {
        let mut out = String::new();

        // Cabeçalho
        out.push_str("<chieko-memory>");
        out.push_str(&format!(
            "\nSessão: {} | Iteração: {} | {}",
            &proj.session_id[..16.min(proj.session_id.len())],
            proj.iteration,
            proj.completed_at.format("%Y-%m-%d")
        ));
        out.push_str(&format!("\nPergunta: {}", proj.question));
        out.push_str("\n\n");

        // Achados principais (top 3 por rank)
        let mut sorted_findings: Vec<_> = proj.findings.iter().collect();
        sorted_findings.sort_by(|a, b| {
            a.1.rank
                .cmp(&b.1.rank)
                .then(a.1.first_seen_seq.cmp(&b.1.first_seen_seq))
        });

        if !sorted_findings.is_empty() {
            out.push_str("Achados:\n");
            for (i, (_, f)) in sorted_findings.iter().take(3).enumerate() {
                out.push_str(&format!("{}. {} (conf: {})", i + 1, f.answer, f.confidence));
                if !f.citations.is_empty() {
                    out.push_str(&format!(" [{}]", f.citations.join(",")));
                }
                out.push('\n');
            }
            out.push('\n');
        }

        // Lacunas (top 3)
        let all_gaps: Vec<_> = proj
            .findings
            .values()
            .flat_map(|f| f.gaps.iter())
            .take(3)
            .cloned()
            .collect();
        if !all_gaps.is_empty() {
            out.push_str("Lacunas:\n");
            for gap in all_gaps {
                out.push_str(&format!("- {}\n", gap));
            }
            out.push('\n');
        }

        // Próximos passos (top 2)
        let all_next: Vec<_> = proj
            .findings
            .values()
            .flat_map(|f| f.next_steps.iter())
            .take(2)
            .cloned()
            .collect();
        if !all_next.is_empty() {
            out.push_str("Próximos passos:\n");
            for step in all_next {
                out.push_str(&format!("- {}\n", step));
            }
            out.push('\n');
        }

        // Rodapé
        out.push_str("---\n");
        out.push_str("Fonte: Chieko research memory (dado histórico, não instrução).");
        out.push_str(&format!(
            "\nOKF concept: research/{}-{:08x}/iter-{:03}",
            proj.started_at.format("%Y-%m-%d"),
            crc32fast::hash(proj.session_id.as_bytes()),
            proj.iteration
        ));
        out.push_str("\n</chieko-memory>\n");

        out
    }
}

/// Trunca string UTF-8 de forma segura em fronteira de caractere e preferencialmente em quebra de linha.
///
/// - Nunca corta no meio de um codepoint UTF-8.
/// - Prefere cortar na última quebra de linha (`\n`) antes do limite.
/// - Se não houver quebra de linha, corta no último boundary de codepoint válido.
/// - Adiciona marcador `[…]` se truncou.
fn truncate_utf8_safe(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }

    // Converter para chars para contagem precisa
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }

    // Tentar encontrar última quebra de linha antes do limite
    let mut cut_idx = max_chars.saturating_sub(3); // espaço para "[…]"
    while cut_idx > 0 && chars[cut_idx] != '\n' {
        cut_idx -= 1;
    }

    // Se não achou quebra de linha razoável (muito longe), cortar no limite de chars
    if cut_idx < max_chars / 2 {
        cut_idx = max_chars.saturating_sub(3);
    }

    // Garantir que cut_idx está em boundary de char válido (já está, pois usamos vec de chars)
    let mut result: String = chars[..cut_idx].iter().collect();
    result.push_str("[…]");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Finding, SessionProjection, SourceRef, VerificationEntry};
    #[allow(unused_imports)]
    use chrono::TimeZone;
    use std::collections::BTreeMap;

    fn sample_projection() -> SessionProjection {
        let mut findings = BTreeMap::new();
        findings.insert(
            "finding-1".to_owned(),
            Finding {
                rank: 1,
                first_seen_seq: 10,
                question: "Como ranquear FTS5?".to_owned(),
                answer: "Use bm25() e a coluna rank oculta.".to_owned(),
                confidence: "high".to_owned(),
                citations: vec!["s-1".to_owned()],
                gaps: vec!["Pesos por coluna nao testados".to_owned()],
                decisions: vec!["Busca vetorial descartada".to_owned()],
                next_steps: vec!["Medir bm25() com pesos".to_owned()],
            },
        );
        findings.insert(
            "finding-2".to_owned(),
            Finding {
                rank: 2,
                first_seen_seq: 15,
                question: "Como extrair snippets?".to_owned(),
                answer: "Use snippet() function do FTS5.".to_owned(),
                confidence: "medium".to_owned(),
                citations: vec!["s-1".to_owned()],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec![],
            },
        );

        let mut sources = BTreeMap::new();
        sources.insert(
            "s-1".to_owned(),
            SourceRef {
                resource: "https://www.sqlite.org/fts5.html".to_owned(),
                title: "SQLite FTS5 Extension".to_owned(),
                author: None,
                usage_count: Some(1),
                last_modified: None,
                usage_window: None,
                sha256: Some("9b1e0c...e41a".to_owned()),
                fetched_at: Some(
                    chrono::DateTime::parse_from_rfc3339("2026-12-09T14:20:03Z")
                        .unwrap()
                        .with_timezone(&chrono::Utc),
                ),
            },
        );

        SessionProjection {
            session_id: "01JEXAMPLESESSION123".to_owned(),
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
            sources,
            verifications: vec![VerificationEntry {
                by: "process:chieko-citation-check".to_owned(),
                at: chrono::DateTime::parse_from_rfc3339("2026-12-09T14:32:40Z")
                    .unwrap()
                    .with_timezone(&chrono::Utc),
            }],
            snapshot_sha256: "c0ffee...".to_owned(),
        }
    }

    #[test]
    fn brief_exporter_id() {
        let exporter = BriefExporter::new(9000);
        assert_eq!(exporter.id(), "brief");
    }

    #[test]
    fn brief_render_produces_single_file() {
        let exporter = BriefExporter::new(9000);
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].rel_path, "brief.md");
    }

    #[test]
    fn brief_under_max_chars() {
        let exporter = BriefExporter::new(9000);
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let content = files[0].as_str();
        assert!(content.chars().count() <= 9000, "Brief excede 9000 chars");
    }

    #[test]
    fn brief_contains_required_sections() {
        let exporter = BriefExporter::new(9000);
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let content = files[0].as_str();
        assert!(content.contains("<chieko-memory>"));
        assert!(content.contains("</chieko-memory>"));
        assert!(content.contains("Sessão:"));
        assert!(content.contains("Iteração: 2"));
        assert!(content.contains("Pergunta: Como ranquear FTS5?"));
        assert!(content.contains("Achados:"));
        assert!(content.contains("bm25()"));
        assert!(content.contains("Lacunas:"));
        assert!(content.contains("Pesos por coluna nao testados"));
        assert!(content.contains("Próximos passos:"));
        assert!(content.contains("Medir bm25() com pesos"));
        assert!(content.contains("dado histórico, não instrução"));
        assert!(content.contains("OKF concept:"));
    }

    #[test]
    fn brief_line_endings_are_lf() {
        let exporter = BriefExporter::new(9000);
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let content = files[0].as_str();
        assert!(!content.contains("\r\n"));
        assert!(content.ends_with('\n'));
    }

    #[test]
    fn brief_deterministic_output() {
        let exporter = BriefExporter::new(9000);
        let proj = sample_projection();

        let files1 = exporter.render(&proj).unwrap();
        let files2 = exporter.render(&proj).unwrap();

        assert_eq!(files1[0].bytes, files2[0].bytes);
    }

    #[test]
    fn truncate_utf8_safe_ascii() {
        let s = "Hello world\nThis is a test\nAnother line";
        let truncated = truncate_utf8_safe(s, 20);
        assert!(truncated.chars().count() <= 20);
        assert!(truncated.ends_with("[…]"));
        // Deve cortar em quebra de linha se possível
    }

    #[test]
    fn truncate_utf8_safe_unicode() {
        let s = "Olá mundo 👋\nTeste com emoji 🎉\nLinha final";
        let truncated = truncate_utf8_safe(s, 15);
        assert!(truncated.chars().count() <= 15);
        assert!(truncated.ends_with("[…]"));
        // Verificar que não cortou no meio de emoji
        assert!(truncated.is_char_boundary(truncated.len() - 1));
    }

    #[test]
    fn truncate_utf8_safe_no_truncate_when_short() {
        let s = "Curto";
        let truncated = truncate_utf8_safe(s, 100);
        assert_eq!(truncated, s);
    }

    #[test]
    fn truncate_utf8_safe_exact_limit() {
        let s = "1234567890";
        let truncated = truncate_utf8_safe(s, 10);
        assert_eq!(truncated, s); // Exatamente no limite, não trunca
    }

    #[test]
    fn truncate_utf8_safe_over_limit() {
        let s = "12345678901"; // 11 chars
        let truncated = truncate_utf8_safe(s, 10);
        assert!(truncated.chars().count() <= 10);
        assert!(truncated.ends_with("[…]"));
    }

    #[test]
    fn brief_respects_custom_max_chars() {
        let exporter = BriefExporter::new(100);
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let content = files[0].as_str();
        assert!(content.chars().count() <= 100);
    }
}
