//! Tipos puros de entrada/projeção do exportador de memória.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Achado (finding) de uma iteração de pesquisa.
///
/// Ordenação estável: por `(rank, first_seen_seq)` — ambas vêm do event log,
/// não de relógio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Ordem de prioridade (1 = mais importante). Vem da síntese.
    pub rank: u32,
    /// Seq do evento onde o achado apareceu pela primeira vez.
    pub first_seen_seq: u64,
    /// Pergunta original que gerou este achado.
    pub question: String,
    /// Resposta/resumo do achado.
    pub answer: String,
    /// Nível de confiança: "high" | "medium" | "low".
    pub confidence: String,
    /// IDs das fontes citadas (chaves de `sources` na projeção).
    pub citations: Vec<String>,
    /// Lacunas identificadas.
    pub gaps: Vec<String>,
    /// Decisões tomadas.
    pub decisions: Vec<String>,
    /// Próximos passos sugeridos.
    pub next_steps: Vec<String>,
}

/// Entrada de verificação (trust tier OKF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEntry {
    /// Ator: `<producer>/<version>` ou `human:<id>` | `process:<name>` | `team:<name>`.
    pub by: String,
    /// Timestamp RFC 3339 do evento de verificação (vem do log, não do relógio).
    pub at: DateTime<Utc>,
}

/// Snapshot de uma iteração concluída (imutável após escrita).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IterationSnapshot {
    /// Número da iteração (1-based).
    pub iteration: u32,
    /// Timestamp de quando a iteração foi fechada (evento `IterationCompleted.at`).
    pub completed_at: DateTime<Utc>,
    /// Seq do último evento incluído.
    pub upto_seq: u64,
    /// Achados desta iteração (chave estável = `finding-{rank}-{first_seen_seq}`).
    pub findings: BTreeMap<String, Finding>,
    /// Verificações desta iteração.
    pub verifications: Vec<VerificationEntry>,
    /// Hash JCS da projeção no momento da escrita (para idempotência).
    pub snapshot_sha256: String,
}

/// Projeção completa da sessão até `upto_seq`.
///
/// É **pura**: construída só do event log, sem relógio e sem I/O.
/// Chaves em `BTreeMap` para ordem determinística.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProjection {
    /// ID da sessão de pesquisa (ULID/UUID).
    pub session_id: String,
    /// Número da iteração que acabou de fechar.
    pub iteration: u32,
    /// Se é a iteração final da sessão.
    pub is_final: bool,
    /// Timestamp de início da sessão (do primeiro evento `Started`).
    pub started_at: DateTime<Utc>,
    /// Timestamp de fechamento desta iteração (do evento `IterationCompleted`).
    pub completed_at: DateTime<Utc>,
    /// Seq do último evento incluído na projeção.
    pub upto_seq: u64,
    /// Pergunta principal da sessão.
    pub question: String,
    /// Todos os achados acumulados até esta iteração (ordenados por rank, first_seen_seq).
    pub findings: BTreeMap<String, Finding>,
    /// Fontes citadas (chave = ID da citação, ex.: `s-3f9a1c2e`).
    pub sources: BTreeMap<String, SourceRef>,
    /// Verificações acumuladas (ordenadas por `at`).
    pub verifications: Vec<VerificationEntry>,
    /// Hash JCS canônico desta projeção (preenchido por `project()`).
    pub snapshot_sha256: String,
}

/// Referência a uma fonte citada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    /// URL original.
    pub resource: String,
    /// Título da fonte.
    pub title: String,
    /// Autor (opcional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Contagem de usos nesta sessão.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_count: Option<u32>,
    /// Última modificação conhecida (opcional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<DateTime<Utc>>,
    /// Janela de uso (opcional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_window: Option<String>,
    /// SHA-256 do conteúdo fetchado (hex, 64 chars).
    #[serde(rename = "x-chieko-sha256", skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Quando foi fetchado (timestamp do evento de fetch).
    #[serde(
        rename = "x-chieko-fetched-at",
        skip_serializing_if = "Option::is_none"
    )]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// Arquivo renderizado por um exportador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFile {
    /// Caminho relativo dentro do bundle (ex.: `research/.../iter-002.md`).
    /// Sempre com separador `/` (POSIX), sem `..`, sem componente vazio.
    pub rel_path: String,
    /// Conteúdo UTF-8 com finais de linha **LF** (`\n`).
    pub bytes: Vec<u8>,
}

impl RenderedFile {
    /// Cria um novo arquivo renderizado.
    pub fn new(rel_path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            rel_path: rel_path.into(),
            bytes: bytes.into(),
        }
    }

    /// Retorna o conteúdo como string (lossy se não for UTF-8 válido).
    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes).unwrap_or("<invalid utf-8>")
    }
}

/// Erros de exportação.
#[derive(Debug, Error)]
pub enum ExportError {
    /// Falha de serialização (YAML/JSON).
    #[error("serialização: {0}")]
    Serde(#[from] serde_json::Error),
    /// Falha de formatação YAML (frontmatter).
    #[error("YAML: {0}")]
    Yaml(String),
    /// Erro de I/O na escrita atômica.
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    /// Caminho relativo inválido (contém `..`, vazio, absoluto, etc.).
    #[error("caminho relativo inválido: {0}")]
    InvalidPath(String),
    /// Truncamento do brief falhou (não deveria acontecer com UTF-8 válido).
    #[error("truncamento do brief: {0}")]
    BriefTruncate(String),
}

/// Trait para exportadores de memória puros.
///
/// Implementações **não** fazem I/O, **não** leem relógio, **não** chamam LLM.
/// Recebem uma `SessionProjection` e devolvem arquivos renderizados.
pub trait MemoryExporter: Send + Sync {
    /// Identificador estável do exportador (ex.: `"okf"`, `"skill"`, `"brief"`).
    fn id(&self) -> &'static str;

    /// Renderiza a projeção em arquivos.
    ///
    /// # Errors
    ///
    /// [`ExportError`] se a serialização falhar ou caminhos forem inválidos.
    fn render(&self, projection: &SessionProjection) -> Result<Vec<RenderedFile>, ExportError>;
}

impl std::fmt::Debug for dyn MemoryExporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryExporter")
            .field("id", &self.id())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn finding_serialization_roundtrip() {
        let f = Finding {
            rank: 1,
            first_seen_seq: 10,
            question: "Q".into(),
            answer: "A".into(),
            confidence: "high".into(),
            citations: vec!["s-1".into()],
            gaps: vec!["gap".into()],
            decisions: vec!["dec".into()],
            next_steps: vec!["next".into()],
        };
        let json = serde_json::to_string(&f).unwrap();
        let back: Finding = serde_json::from_str(&json).unwrap();
        assert_eq!(f, back);
    }

    #[test]
    fn verification_entry_serialization_roundtrip() {
        let v = VerificationEntry {
            by: "process:test".into(),
            at: Utc.with_ymd_and_hms(2026, 12, 9, 14, 32, 40).unwrap(),
        };
        let json = serde_json::to_string(&v).unwrap();
        let back: VerificationEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(v, back);
    }

    #[test]
    fn source_ref_serialization_roundtrip() {
        let s = SourceRef {
            resource: "https://example.com".into(),
            title: "Example".into(),
            author: Some("Author".into()),
            usage_count: Some(3),
            last_modified: Some(Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()),
            usage_window: Some("2026-01-01/2026-12-31".into()),
            sha256: Some("abc123".into()),
            fetched_at: Some(Utc.with_ymd_and_hms(2026, 12, 9, 14, 20, 3).unwrap()),
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: SourceRef = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn session_projection_uses_btreemap_for_stable_order() {
        let mut proj = SessionProjection {
            session_id: "s".into(),
            iteration: 1,
            is_final: false,
            started_at: Utc::now(),
            completed_at: Utc::now(),
            upto_seq: 1,
            question: "Q".into(),
            findings: BTreeMap::new(),
            sources: BTreeMap::new(),
            verifications: vec![],
            snapshot_sha256: String::new(),
        };
        // Inserção fora de ordem
        proj.findings.insert(
            "b".into(),
            Finding {
                rank: 2,
                first_seen_seq: 20,
                question: "".into(),
                answer: "".into(),
                confidence: "".into(),
                citations: vec![],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec![],
            },
        );
        proj.findings.insert(
            "a".into(),
            Finding {
                rank: 1,
                first_seen_seq: 10,
                question: "".into(),
                answer: "".into(),
                confidence: "".into(),
                citations: vec![],
                gaps: vec![],
                decisions: vec![],
                next_steps: vec![],
            },
        );
        // BTreeMap itera em ordem de chave ("a", "b")
        let keys: Vec<_> = proj.findings.keys().cloned().collect();
        assert_eq!(keys, vec!["a", "b"]);
    }

    #[test]
    fn rendered_file_creation() {
        let f = RenderedFile::new("test.md", b"---\ntitle: X\n---\n\nBody\n");
        assert_eq!(f.rel_path, "test.md");
        assert_eq!(f.as_str(), "---\ntitle: X\n---\n\nBody\n");
    }
}
