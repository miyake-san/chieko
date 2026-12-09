//! Exportador OKF v0.3 — bundle Markdown + YAML frontmatter.
//
//! Regras v0.3 implementadas:
//! - `index.md` raiz com `okf_version: "0.3"`, `title`, `description`, `license`.
//! - **`type` obrigatório** em cada conceito (arquivo .md não reservado).
//! - `generated.at` vem do evento de síntese (não do relógio).
//! - `verified` preenchido após checagem de citações → `machine-confirmed`;
//!   promovido a `human-reviewed` via `chieko memory verify`.
//! - Caminhos relativos ao arquivo (regra v0.3: sem `/` = relativo ao arquivo).
//! - `tags` como lista YAML.
//! - Finais de linha LF.
//! - Frontmatter com chaves em ordem alfabética, strings ambíguas entre aspas.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::types::{ExportError, MemoryExporter, RenderedFile, SessionProjection, SourceRef};

/// Exportador OKF v0.3 canônico.
#[derive(Debug, Clone, Default)]
pub struct OkfExporter {
    /// Raiz do bundle OKF (ex.: `memory/okf`).
    pub bundle_root: String,
    /// Licença SPDX para o `index.md` raiz.
    pub license: String,
    /// Dias até `stale_after` (padrão: 90).
    pub stale_after_days: u32,
}

impl OkfExporter {
    /// Cria um novo exportador OKF.
    pub fn new(bundle_root: impl Into<String>, license: impl Into<String>) -> Self {
        Self {
            bundle_root: bundle_root.into(),
            license: license.into(),
            stale_after_days: 90,
        }
    }

    /// Define dias até `stale_after`.
    #[must_use]
    pub fn with_stale_after_days(mut self, days: u32) -> Self {
        self.stale_after_days = days;
        self
    }
}

impl MemoryExporter for OkfExporter {
    fn id(&self) -> &'static str {
        "okf"
    }

    fn render(&self, proj: &SessionProjection) -> Result<Vec<RenderedFile>, ExportError> {
        let mut files = Vec::new();

        // Diretório base da sessão
        let session_dir = format!(
            "research/{}-{:08x}",
            proj.started_at.format("%Y-%m-%d"),
            crc32fast::hash(proj.session_id.as_bytes())
        );

        // 1. index.md raiz do bundle
        files.push(self.render_root_index(&session_dir)?);

        // 2. log.md raiz
        files.push(self.render_root_log(proj, &session_dir)?);

        // 3. index.md da sessão
        files.push(self.render_session_index(proj, &session_dir)?);

        // 4. log.md da sessão
        files.push(self.render_session_log(proj, &session_dir)?);

        // 5. summary.md (estado acumulado, reescrito a cada iteração)
        files.push(self.render_summary(proj, &session_dir)?);

        // 6. iter-NNN.md (imutável)
        files.push(self.render_iteration(proj, &session_dir)?);

        Ok(files)
    }
}

impl OkfExporter {
    fn render_root_index(&self, session_dir: &str) -> Result<RenderedFile, ExportError> {
        let mut meta = Map::new();
        meta.insert("okf_version".into(), Value::String("0.3".into()));
        meta.insert("title".into(), Value::String("Chieko Memory Bundle".into()));
        meta.insert(
            "description".into(),
            Value::String("Memórias exportáveis de pesquisas Chieko".into()),
        );
        meta.insert("license".into(), Value::String(self.license.clone()));

        let body = format!(
            "* [Pesquisas]({}/index.md) - Índice de sessões de pesquisa\n",
            session_dir
        );

        Ok(RenderedFile::new(
            "index.md",
            render_frontmatter(&meta, &body),
        ))
    }

    fn render_root_log(
        &self,
        proj: &SessionProjection,
        session_dir: &str,
    ) -> Result<RenderedFile, ExportError> {
        let date_str = proj.completed_at.format("%Y-%m-%d").to_string();
        let body = format!(
            "## {}\n\n- **Creation** [Iteração {}]({}/iter-{:03}.md) — sessão `{}`\n",
            date_str, proj.iteration, session_dir, proj.iteration, proj.session_id
        );

        Ok(RenderedFile::new("log.md", format!("{}\n", body)))
    }

    fn render_session_index(
        &self,
        proj: &SessionProjection,
        session_dir: &str,
    ) -> Result<RenderedFile, ExportError> {
        let mut meta = Map::new();
        meta.insert("okf_version".into(), Value::String("0.3".into()));
        meta.insert(
            "title".into(),
            Value::String(format!("Sessão {}", proj.session_id)),
        );
        meta.insert(
            "description".into(),
            Value::String(format!("Pesquisa: {}", proj.question)),
        );
        meta.insert("license".into(), Value::String(self.license.clone()));

        let iter_link = format!("./iter-{:03}.md", proj.iteration);
        let summary_link = "./summary.md";
        let body = format!(
            "* [Iteração {}]({}) - {}\n* [Resumo acumulado]({}) - Estado atual\n",
            proj.iteration,
            iter_link,
            proj.completed_at.format("%Y-%m-%d"),
            summary_link
        );

        Ok(RenderedFile::new(
            format!("{}/index.md", session_dir),
            render_frontmatter(&meta, &body),
        ))
    }

    fn render_session_log(
        &self,
        proj: &SessionProjection,
        session_dir: &str,
    ) -> Result<RenderedFile, ExportError> {
        let date_str = proj.completed_at.format("%Y-%m-%d").to_string();
        let iter_link = format!("./iter-{:03}.md", proj.iteration);
        let body = format!(
            "## {}\n\n- **Creation** [Iteração {}]({})\n",
            date_str, proj.iteration, iter_link
        );

        Ok(RenderedFile::new(
            format!("{}/log.md", session_dir),
            format!("{}\n", body),
        ))
    }

    fn render_summary(
        &self,
        proj: &SessionProjection,
        session_dir: &str,
    ) -> Result<RenderedFile, ExportError> {
        let mut meta = Map::new();
        meta.insert("type".into(), Value::String("Research Summary".into()));
        meta.insert(
            "title".into(),
            Value::String(format!("Resumo acumulado — iteração {}", proj.iteration)),
        );
        meta.insert(
            "description".into(),
            Value::String(format!(
                "Estado acumulado da pesquisa \"{}\" após iteração {}",
                proj.question, proj.iteration
            )),
        );
        meta.insert("status".into(), Value::String("stable".into()));
        meta.insert(
            "generated".into(),
            json!({
                "by": "chieko/0.4.0",
                "at": proj.completed_at.to_rfc3339()
            }),
        );
        meta.insert(
            "verified".into(),
            json!(
                proj.verifications
                    .iter()
                    .map(|v| json!({
                        "by": v.by,
                        "at": v.at.to_rfc3339()
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        meta.insert(
            "stale_after".into(),
            Value::String(
                (proj.completed_at + chrono::Duration::days(self.stale_after_days as i64))
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
            ),
        );

        // Tags como lista YAML
        let tags: Vec<Value> = vec!["chieko".into(), "research".into(), "summary".into()];
        meta.insert("tags".into(), Value::Array(tags));

        // x-chieko-* fields
        meta.insert(
            "x-chieko-session-id".into(),
            Value::String(proj.session_id.clone()),
        );
        meta.insert(
            "x-chieko-iteration".into(),
            Value::String(proj.iteration.to_string()),
        );
        meta.insert(
            "x-chieko-snapshot-sha256".into(),
            Value::String(proj.snapshot_sha256.clone()),
        );

        // Body: achados acumulados
        let mut body = String::new();
        body.push_str(&format!(
            "# Resumo Acumulado (iteração {})\n\n",
            proj.iteration
        ));
        body.push_str(&format!("**Pergunta:** {}\n\n", proj.question));

        if proj.findings.is_empty() {
            body.push_str("*Nenhum achado ainda.*\n");
        } else {
            body.push_str("## Achados\n\n");
            for f in proj.findings.values() {
                body.push_str(&format!("### {}\n\n", f.question));
                body.push_str(&format!("{}\n\n", f.answer));
                body.push_str(&format!("**Confiança:** {}\n\n", f.confidence));
                if !f.citations.is_empty() {
                    body.push_str("**Fontes:** ");
                    body.push_str(&f.citations.join(", "));
                    body.push_str("\n\n");
                }
            }
        }

        body.push_str(&format!(
            "\n---\n*Atualizado em {} · Iteração {}/{}\n",
            proj.completed_at.format("%Y-%m-%d %H:%M UTC"),
            proj.iteration,
            if proj.is_final {
                "final"
            } else {
                "em andamento"
            }
        ));

        Ok(RenderedFile::new(
            format!("{}/summary.md", session_dir),
            render_frontmatter(&meta, &body),
        ))
    }

    fn render_iteration(
        &self,
        proj: &SessionProjection,
        session_dir: &str,
    ) -> Result<RenderedFile, ExportError> {
        let mut meta = Map::new();
        meta.insert("type".into(), Value::String("Research Iteration".into()));
        meta.insert(
            "title".into(),
            Value::String(format!("{} — iteração {}", proj.question, proj.iteration)),
        );
        meta.insert(
            "description".into(),
            Value::String(format!(
                "Achados da iteração {} sobre \"{}\"; use para retomar a pesquisa ou reaproveitar fontes verificadas.",
                proj.iteration, proj.question
            )),
        );
        meta.insert("status".into(), Value::String("stable".into()));
        meta.insert(
            "generated".into(),
            json!({
                "by": "chieko/0.4.0",
                "at": proj.completed_at.to_rfc3339()
            }),
        );
        meta.insert(
            "verified".into(),
            json!(
                proj.verifications
                    .iter()
                    .map(|v| json!({
                        "by": v.by,
                        "at": v.at.to_rfc3339()
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        meta.insert(
            "stale_after".into(),
            Value::String(
                (proj.completed_at + chrono::Duration::days(self.stale_after_days as i64))
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
            ),
        );

        // Tags como lista YAML
        let tags: Vec<Value> = vec!["chieko".into(), "research".into(), "iteration".into()];
        meta.insert("tags".into(), Value::Array(tags));

        // x-chieko-* fields
        meta.insert(
            "x-chieko-session-id".into(),
            Value::String(proj.session_id.clone()),
        );
        meta.insert(
            "x-chieko-iteration".into(),
            Value::String(proj.iteration.to_string()),
        );
        meta.insert(
            "x-chieko-memory-id".into(),
            Value::String(memory_id(&proj.session_id, proj.iteration)),
        );
        meta.insert(
            "x-chieko-event-range".into(),
            json!({
                "from_seq": proj.upto_seq.saturating_sub(100).max(1),
                "to_seq": proj.upto_seq
            }),
        );
        meta.insert(
            "x-chieko-snapshot-sha256".into(),
            Value::String(proj.snapshot_sha256.clone()),
        );

        // Sources referenciadas nesta iteração (coletar das citações dos achados)
        let mut cited_sources: BTreeMap<String, &SourceRef> = BTreeMap::new();
        for finding in proj.findings.values() {
            for cite in &finding.citations {
                if let Some(src) = proj.sources.get(cite) {
                    cited_sources.insert(cite.clone(), src);
                }
            }
        }

        if !cited_sources.is_empty() {
            let sources_json: Vec<Value> = cited_sources
                .iter()
                .map(|(id, src)| {
                    let mut m = Map::new();
                    m.insert("id".into(), Value::String(id.clone()));
                    m.insert("resource".into(), Value::String(src.resource.clone()));
                    m.insert("title".into(), Value::String(src.title.clone()));
                    if let Some(author) = &src.author {
                        m.insert("author".into(), Value::String(author.clone()));
                    }
                    if let Some(count) = src.usage_count {
                        m.insert("usage_count".into(), Value::Number(count.into()));
                    }
                    if let Some(modif) = src.last_modified {
                        m.insert("last_modified".into(), Value::String(modif.to_rfc3339()));
                    }
                    if let Some(sha) = &src.sha256 {
                        m.insert("x-chieko-sha256".into(), Value::String(sha.clone()));
                    }
                    if let Some(fetched) = src.fetched_at {
                        m.insert(
                            "x-chieko-fetched-at".into(),
                            Value::String(fetched.to_rfc3339()),
                        );
                    }
                    Value::Object(m)
                })
                .collect();
            meta.insert("sources".into(), Value::Array(sources_json));
        }

        // Body
        let mut body = String::new();
        body.push_str(&format!("# Pergunta\n\n{}\n\n", proj.question));
        body.push_str("# Achados\n\n");

        // Ordenar achados por rank, first_seen_seq
        let mut sorted_findings: Vec<_> = proj.findings.iter().collect();
        sorted_findings.sort_by(|a, b| {
            a.1.rank
                .cmp(&b.1.rank)
                .then(a.1.first_seen_seq.cmp(&b.1.first_seen_seq))
        });

        for (i, (_key, f)) in sorted_findings.iter().enumerate() {
            body.push_str(&format!(
                "{}. {} (confiança: {})",
                i + 1,
                f.answer,
                f.confidence
            ));
            if !f.citations.is_empty() {
                body.push_str(&format!("[^{}]", f.citations.join(", ^")));
            }
            body.push('\n');
            body.push('\n');
        }

        if !proj.findings.is_empty() {
            body.push_str("# Lacunas\n\n");
            let mut all_gaps = Vec::new();
            for f in proj.findings.values() {
                all_gaps.extend(f.gaps.iter().cloned());
            }
            if all_gaps.is_empty() {
                body.push_str("*Nenhuma lacuna identificada.*\n\n");
            } else {
                for gap in all_gaps {
                    body.push_str(&format!("- {}\n", gap));
                }
                body.push('\n');
            }

            body.push_str("# Decisões\n\n");
            let mut all_decisions = Vec::new();
            for f in proj.findings.values() {
                all_decisions.extend(f.decisions.iter().cloned());
            }
            if all_decisions.is_empty() {
                body.push_str("*Nenhuma decisão registrada.*\n\n");
            } else {
                for dec in all_decisions {
                    body.push_str(&format!("- {}\n", dec));
                }
                body.push('\n');
            }

            body.push_str("# Próximos passos\n\n");
            let mut all_next = Vec::new();
            for f in proj.findings.values() {
                all_next.extend(f.next_steps.iter().cloned());
            }
            if all_next.is_empty() {
                body.push_str("*Nenhum próximo passo.*\n\n");
            } else {
                for step in all_next {
                    body.push_str(&format!("- {}\n", step));
                }
                body.push('\n');
            }
        }

        // Referências
        if proj.iteration > 1 {
            body.push_str(&format!(
                "Anterior: [iteração {}](./iter-{:03}.md) · ",
                proj.iteration - 1,
                proj.iteration - 1
            ));
        }
        body.push_str("Estado acumulado: [summary](./summary.md)\n\n");

        // Rodapé de citações
        for (id, src) in cited_sources {
            body.push_str(&format!("[^{id}]: {} ({})\n", src.title, src.resource));
        }

        Ok(RenderedFile::new(
            format!("{}/iter-{:03}.md", session_dir, proj.iteration),
            render_frontmatter(&meta, &body),
        ))
    }
}

/// Renderiza frontmatter YAML + corpo Markdown com finais de linha LF.
/// Chaves em ordem alfabética, strings ambíguas entre aspas.
fn render_frontmatter(meta: &Map<String, Value>, body: &str) -> Vec<u8> {
    use serde_yaml_ng::to_string;

    let yaml = to_string(meta).unwrap_or_else(|_| String::new());
    // Garantir LF e formato correto
    let output = format!("---\n{}---\n\n{}\n", yaml.trim_end(), body.trim_end());
    output.replace("\r\n", "\n").into_bytes()
}

/// Gera memory_id determinístico: hex16(sha256("chieko-memory\0" ‖ session_id ‖ "\0" ‖ iteration))
fn memory_id(session_id: &str, iteration: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"chieko-memory\0");
    hasher.update(session_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(iteration.to_be_bytes());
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
    use crate::types::{Finding, SessionProjection, SourceRef, VerificationEntry};
    #[allow(unused_imports)]
    use chrono::TimeZone;
    use std::collections::BTreeMap;
    // chrono::TimeZone is used via chrono::DateTime::parse_from_rfc3339()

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
                gaps: vec!["Pesos por coluna não testados".to_owned()],
                decisions: vec!["Busca vetorial descartada".to_owned()],
                next_steps: vec!["Medir bm25() com pesos".to_owned()],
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
            session_id: "01JEXAMPLESESSION".to_owned(),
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
            snapshot_sha256: "c0ffee...".to_owned(), // placeholder
        }
    }

    #[test]
    fn okf_exporter_id() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        assert_eq!(exporter.id(), "okf");
    }

    #[test]
    fn okf_render_produces_expected_files() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        // Deve gerar 6 arquivos: index.md, log.md, session/index.md, session/log.md, summary.md, iter-002.md
        assert_eq!(files.len(), 6);

        let paths: Vec<_> = files.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(paths.contains(&"index.md"));
        assert!(paths.contains(&"log.md"));
        assert!(
            paths
                .iter()
                .any(|p| p.starts_with("research/") && p.ends_with("/index.md"))
        );
        assert!(
            paths
                .iter()
                .any(|p| p.starts_with("research/") && p.ends_with("/log.md"))
        );
        assert!(
            paths
                .iter()
                .any(|p| p.starts_with("research/") && p.ends_with("/summary.md"))
        );
        assert!(
            paths
                .iter()
                .any(|p| p.starts_with("research/") && p.ends_with("/iter-002.md"))
        );
    }

    #[test]
    fn okf_iter_file_has_required_type_field() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let iter_file = files
            .iter()
            .find(|f| f.rel_path.ends_with("iter-002.md"))
            .expect("iter-002.md deve existir");
        let content = iter_file.as_str();

        // Verificar frontmatter tem `type: Research Iteration`
        assert!(content.contains("type: Research Iteration"));
        // Verificar okf_version não está no conceito (só no index.md raiz)
        assert!(!content.lines().take(20).any(|l| l.contains("okf_version")));
        // Verificar generated.at vem do evento
        assert!(content.contains("generated:"));
        assert!(content.contains("2026-12-09T14:32:10"));
        // Verificar verified preenchido
        assert!(content.contains("verified:"));
        assert!(content.contains("process:chieko-citation-check"));
        // Verificar tags como lista YAML
        assert!(content.contains("tags:"));
        assert!(content.contains("- chieko"));
        assert!(content.contains("- research"));
        assert!(content.contains("- iteration"));
        // Verificar sources com resource obrigatório
        assert!(content.contains("sources:"));
        assert!(content.contains("resource: https://www.sqlite.org/fts5.html"));
        // Verificar x-chieko-snapshot-sha256
        assert!(content.contains("x-chieko-snapshot-sha256:"));
    }

    #[test]
    fn okf_root_index_has_okf_version() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let root_index = files
            .iter()
            .find(|f| f.rel_path == "index.md")
            .expect("index.md raiz deve existir");
        let content = root_index.as_str();

        // serde_yaml_ng outputs strings with single quotes by default
        assert!(content.contains("okf_version: '0.3'"));
        assert!(content.contains("title: Chieko Memory Bundle"));
        assert!(content.contains("license: CC-BY-4.0"));
    }

    #[test]
    fn okf_line_endings_are_lf() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        for f in &files {
            let content = f.as_str();
            assert!(
                !content.contains("\r\n"),
                "Arquivo {} contém CRLF",
                f.rel_path
            );
            assert!(
                content.ends_with('\n'),
                "Arquivo {} não termina com LF",
                f.rel_path
            );
        }
    }

    #[test]
    fn okf_relative_paths_rule_v03() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();
        let files = exporter.render(&proj).unwrap();

        let iter_file = files
            .iter()
            .find(|f| f.rel_path.ends_with("iter-002.md"))
            .unwrap();
        let content = iter_file.as_str();

        // Links relativos no corpo devem ser relativos ao arquivo (sem / no início)
        // Ex.: [iteração 1](./iter-001.md) não /iter-001.md
        assert!(content.contains("[iteração 1](./iter-001.md)"));
        assert!(content.contains("[summary](./summary.md)"));
    }

    #[test]
    fn okf_deterministic_output() {
        let exporter = OkfExporter::new("memory/okf", "CC-BY-4.0");
        let proj = sample_projection();

        let files1 = exporter.render(&proj).unwrap();
        let files2 = exporter.render(&proj).unwrap();

        assert_eq!(files1.len(), files2.len());
        for (f1, f2) in files1.iter().zip(files2.iter()) {
            assert_eq!(f1.rel_path, f2.rel_path);
            assert_eq!(f1.bytes, f2.bytes, "Conteúdo deve ser byte-a-byte idêntico");
        }
    }

    #[test]
    fn memory_id_is_stable() {
        let id1 = memory_id("sess-123", 2);
        let id2 = memory_id("sess-123", 2);
        assert_eq!(id1, id2);
        assert_eq!(id1.len(), 32);
    }
}
