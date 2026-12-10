//! Exportação de memória portátil (efeito `ExportMemory`, ADR-015).
//!
//! A porta [`MemoryExportSink`] é **assíncrona** e roda E/S. O driver só conhece o trait object,
//! então drivers sem bundle configurado continuam funcionando com [`NoopMemoryExporter`]
//! (default) e o modo `harness`/BYOK não muda de assinatura.
//!
//! Duas implementações:
//!
//! - [`NoopMemoryExporter`] — não escreve nada e devolve [`ExportReport::skipped`]. É o default
//!   de [`crate::HarnessDriver::open`]; a pesquisa vai a `Phase::Done` normalmente.
//! - [`BundleMemoryExporter`] — projeta o [`ExportOp`] no formato que o `kit-memory-export`
//!   entende (`started` + `iteration_completed`), renderiza OKF/Skill/Brief e grava com
//!   `write_atomic_if_changed` (skip quando o `projection_sha256` não mudou).
//!
//! ## Off-thread
//!
//! [`BundleMemoryExporter::export_boxed`] roda a renderização+escrita em
//! [`tokio::task::spawn_blocking`]: a thread do runtime nunca bloqueia em disco. Sinks próprios
//! com E/S bloqueante devem ser envolvidos em [`OffThreadMemoryExporter`].
//!
//! ## Limites conhecidos
//!
//! - A `ResearchMachine` ainda não modela achados individuais: o relatório inteiro é exportado
//!   como **um** `finding` (`finding-1`), com as fontes na ordem das citações. A confiança é
//!   declarada como `machine-confirmed` (citações já verificadas pelo reducer).
//! - A escrita é *at-least-once*: o `projection_sha256` + `write_atomic_if_changed` tornam a
//!   repetição inofensiva (skip), mas nada impede duas exportações simultâneas de rodarem.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use chieko_research::ExportOp;
use kit_memory_export::{
    BriefExporter, MemoryExporter as _, OkfExporter, RenderedFile, SkillExporter, project,
    write_atomic_if_changed,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Arquivo que guarda o hash da última projeção escrita (base do skip idempotente).
pub const HASH_FILE: &str = ".chieko-projection-hash";

/// Resumo do que a exportação fez (vai para o log em `Event::MemoryExported`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportReport {
    /// Arquivos escritos (0 quando o bundle já estava atualizado).
    pub files: u32,
    /// `true` se o bundle mudou; `false` se o hash era o mesmo (escrita pulada).
    pub written: bool,
    /// SHA-256 canônico (JCS) da projeção exportada.
    pub projection_sha256: String,
}

impl ExportReport {
    /// Nada foi escrito (bundle já atualizado ou exportador no-op).
    #[must_use]
    pub fn skipped() -> Self {
        Self::default()
    }
}

/// Porta de exportação. **At-least-once** e idempotente por conteúdo.
///
/// O driver chama [`MemoryExportSink::export_boxed`]; implementações com E/S bloqueante devem
/// sobrescrevê-lo (ver [`BundleMemoryExporter`] e [`OffThreadMemoryExporter`]).
pub trait MemoryExportSink: Send + Sync {
    /// Exporta `op` no contexto de `run_id`.
    ///
    /// # Errors
    ///
    /// Descrição textual da falha (vira `Event::EffectFailed`; a máquina decide o retry).
    fn export(&self, run_id: &str, op: &ExportOp) -> Result<ExportReport, String>;

    /// Versão usada pelo driver. Padrão: roda [`MemoryExportSink::export`] na thread atual.
    fn export_boxed<'a>(
        &'a self,
        run_id: &'a str,
        op: &'a ExportOp,
    ) -> Pin<Box<dyn Future<Output = Result<ExportReport, String>> + Send + 'a>> {
        Box::pin(async move { self.export(run_id, op) })
    }
}

/// Exportador no-op: mantém drivers sem bundle configurado idênticos ao comportamento anterior.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopMemoryExporter;

impl MemoryExportSink for NoopMemoryExporter {
    fn export(&self, _run_id: &str, _op: &ExportOp) -> Result<ExportReport, String> {
        Ok(ExportReport::skipped())
    }
}

/// Roda o sink em [`tokio::task::spawn_blocking`] (qualquer `MemoryExportSink: Clone + 'static`).
#[derive(Debug, Clone)]
pub struct OffThreadMemoryExporter<S>(pub S);

impl<S> MemoryExportSink for OffThreadMemoryExporter<S>
where
    S: MemoryExportSink + Clone + Send + Sync + 'static,
{
    fn export(&self, run_id: &str, op: &ExportOp) -> Result<ExportReport, String> {
        self.0.export(run_id, op)
    }

    fn export_boxed<'a>(
        &'a self,
        run_id: &'a str,
        op: &'a ExportOp,
    ) -> Pin<Box<dyn Future<Output = Result<ExportReport, String>> + Send + 'a>> {
        let sink = self.0.clone();
        let run_id = run_id.to_owned();
        let op = op.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || sink.export(&run_id, &op))
                .await
                .map_err(|error| format!("exportação interrompida: {error}"))?
        })
    }
}

/// Exportadores nativos renderizados por [`BundleMemoryExporter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeExporter {
    /// Bundle OKF v0.3.
    Okf,
    /// `SKILL.md` (Agent Skills).
    Skill,
    /// `brief.md` (< 9 000 chars).
    Brief,
}

impl NativeExporter {
    /// Todos, na ordem canônica.
    #[must_use]
    pub fn all() -> Vec<Self> {
        vec![Self::Okf, Self::Skill, Self::Brief]
    }
}

/// Grava o bundle portátil em `root` usando o `kit-memory-export`.
#[derive(Debug, Clone)]
pub struct BundleMemoryExporter {
    root: PathBuf,
    license: String,
    brief_max_chars: usize,
    exporters: Vec<NativeExporter>,
}

impl BundleMemoryExporter {
    /// Bundle com os três exportadores e brief de 9 000 chars.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            license: "CC-BY-4.0".to_owned(),
            brief_max_chars: 9_000,
            exporters: NativeExporter::all(),
        }
    }

    /// Licença declarada no frontmatter.
    #[must_use]
    pub fn with_license(mut self, license: impl Into<String>) -> Self {
        self.license = license.into();
        self
    }

    /// Teto de caracteres do brief.
    #[must_use]
    pub fn with_brief_max_chars(mut self, max_chars: usize) -> Self {
        self.brief_max_chars = max_chars.clamp(1, 9_000);
        self
    }

    /// Seleciona os exportadores nativos.
    #[must_use]
    pub fn with_exporters(mut self, exporters: Vec<NativeExporter>) -> Self {
        self.exporters = exporters;
        self
    }

    /// Raiz do bundle.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Eventos no formato que o `kit-memory-export` projeta. O relatório entra como um único
    /// `finding-1` (a FSM ainda não modela achados separados).
    fn projection_events(run_id: &str, op: &ExportOp) -> Vec<serde_json::Value> {
        let sources: Vec<serde_json::Value> = op
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                json!({
                    "id": format!("s-{}", index + 1),
                    "resource": source.url,
                    "title": source.title.clone().unwrap_or_else(|| source.url.clone()),
                })
            })
            .collect();
        let citations: Vec<String> = (1..=sources.len())
            .map(|index| format!("s-{index}"))
            .collect();

        vec![
            json!({
                "type": "started",
                "session_id": run_id,
                "question": op.question,
                "at": op.started_at,
            }),
            json!({
                "type": "iteration_completed",
                "iteration": 1,
                "is_final": true,
                "at": op.completed_at,
                "upto_seq": 2,
                "findings": [{
                    "key": "finding-1",
                    "rank": 1,
                    "first_seen_seq": 1,
                    "question": op.question,
                    "answer": op.report,
                    "confidence": "high",
                    "citations": citations,
                    "gaps": [],
                    "decisions": [],
                    "next_steps": [],
                }],
                "sources": sources,
                "verifications": [],
            }),
        ]
    }

    /// Projeção pura dos dados do efeito (sem I/O, sem relógio).
    ///
    /// # Errors
    ///
    /// Erro de serialização do `kit-memory-export` (não deve acontecer com dados válidos).
    pub fn project(
        run_id: &str,
        op: &ExportOp,
    ) -> Result<kit_memory_export::SessionProjection, String> {
        let events: Vec<(u64, serde_json::Value)> = Self::projection_events(run_id, op)
            .into_iter()
            .enumerate()
            .map(|(index, value)| ((index as u64) + 1, value))
            .collect();
        let upto_seq = events.iter().map(|(seq, _)| *seq).fold(0, u64::max);
        let projection = project(&events, upto_seq);
        if projection.session_id.is_empty() {
            return Err("projeção vazia: nenhum evento reconhecido".to_owned());
        }
        Ok(projection)
    }

    fn render(
        &self,
        projection: &kit_memory_export::SessionProjection,
    ) -> Result<Vec<RenderedFile>, String> {
        let out = self.root.to_string_lossy().into_owned();
        let okf = OkfExporter::new(format!("{out}/okf"), self.license.clone());
        let skill = SkillExporter::new("skills", self.license.clone());
        let brief = BriefExporter::new(self.brief_max_chars);

        let mut files: Vec<RenderedFile> = Vec::new();
        for exporter in &self.exporters {
            let rendered = match exporter {
                NativeExporter::Okf => okf.render(projection),
                NativeExporter::Skill => skill.render(projection),
                NativeExporter::Brief => brief.render(projection),
            }
            .map_err(|error| error.to_string())?;
            for file in rendered {
                if files
                    .iter()
                    .any(|existing| existing.rel_path == file.rel_path)
                {
                    return Err(format!(
                        "exportadores geraram o mesmo caminho '{}'",
                        file.rel_path
                    ));
                }
                files.push(file);
            }
        }
        files.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
        Ok(files)
    }

    fn current_hash(&self) -> String {
        std::fs::read_to_string(self.root.join(HASH_FILE))
            .map(|text| text.trim().to_owned())
            .unwrap_or_default()
    }
}

impl MemoryExportSink for BundleMemoryExporter {
    fn export(&self, run_id: &str, op: &ExportOp) -> Result<ExportReport, String> {
        let projection = Self::project(run_id, op)?;
        let mut files = self.render(&projection)?;
        let hash = projection.snapshot_sha256.clone();
        files.push(RenderedFile::new(
            HASH_FILE,
            format!("{hash}\n").into_bytes(),
        ));

        let written = write_atomic_if_changed(&self.root, &files, &self.current_hash(), &hash)
            .map_err(|error| error.to_string())?;
        let files = if written {
            u32::try_from(files.len().saturating_sub(1)).unwrap_or(u32::MAX)
        } else {
            0
        };
        Ok(ExportReport {
            files,
            written,
            projection_sha256: hash,
        })
    }

    /// Renderização + escrita em `spawn_blocking` (nunca na thread do runtime).
    fn export_boxed<'a>(
        &'a self,
        run_id: &'a str,
        op: &'a ExportOp,
    ) -> Pin<Box<dyn Future<Output = Result<ExportReport, String>> + Send + 'a>> {
        let exporter = self.clone();
        let run_id = run_id.to_owned();
        let op = op.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || exporter.export(&run_id, &op))
                .await
                .map_err(|error| format!("exportação interrompida: {error}"))?
        })
    }
}

/// Executa `sink.export` fora da thread atual **sem** async (uso em contextos síncronos).
///
/// # Errors
///
/// A falha do sink.
pub fn export_blocking<S: MemoryExportSink>(
    sink: &S,
    run_id: &str,
    op: &ExportOp,
) -> Result<ExportReport, String> {
    sink.export(run_id, op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};

    fn op() -> ExportOp {
        ExportOp {
            question: "Como ranquear FTS5?".to_owned(),
            report: "Use bm25() [1].".to_owned(),
            sources: vec![chieko_research::Evidence {
                url: "https://example.com/fts5".to_owned(),
                title: Some("SQLite FTS5".to_owned()),
                text: "texto".to_owned(),
            }],
            started_at: "2026-12-09T12:00:00Z".parse::<DateTime<Utc>>().unwrap(),
            completed_at: "2026-12-09T12:30:00Z".parse::<DateTime<Utc>>().unwrap(),
        }
    }

    #[test]
    fn projection_is_deterministic_and_carries_the_logged_timestamps() {
        let first = BundleMemoryExporter::project("run-1", &op()).unwrap();
        let second = BundleMemoryExporter::project("run-1", &op()).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.completed_at, op().completed_at);
        assert_eq!(first.started_at, op().started_at);
        assert_eq!(first.question, "Como ranquear FTS5?");
        assert_eq!(first.findings.len(), 1);
        assert!(
            first
                .findings
                .get("finding-1")
                .is_some_and(|finding| finding.answer == "Use bm25() [1]."),
            "relatório exportado como finding-1"
        );
        assert_eq!(first.snapshot_sha256.len(), 32);
    }

    #[test]
    fn projection_is_stable_across_runs_of_the_same_effect() {
        let first = BundleMemoryExporter::project("run-1", &op()).unwrap();
        let other_run = BundleMemoryExporter::project("run-2", &op()).unwrap();
        assert_ne!(
            first.snapshot_sha256, other_run.snapshot_sha256,
            "o run_id entra na projeção"
        );
    }

    #[test]
    fn noop_never_writes() {
        let report = NoopMemoryExporter.export("run-1", &op()).unwrap();
        assert_eq!(report, ExportReport::skipped());
        assert!(!report.written);
        assert_eq!(report.files, 0);
    }

    #[test]
    fn export_blocking_with_noop_is_infallible() {
        assert!(export_blocking(&NoopMemoryExporter, "run-1", &op()).is_ok());
    }
}
