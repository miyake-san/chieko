//! CLI do Chieko. Contrato: `docs/rust-migration/handoff-08-apps-cli-web.md` §2.
//!
//! Correções deliberadas: CLI-0 (`--tags a b` **e** `-t a -t b`), CLI-1 (texto literal, sem
//! "markup"), CLI-2 (`report` imprime Markdown **bruto**), CLI-3 (sessão inexistente → stderr e
//! código ≠ 0), CLI-4 (UUID inválido é erro de uso), CLI-6 (`--limit` ≥ 1). Novo: `--json` e
//! `reindex` (KB-3).

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use chieko_core::{ChiekoConfig, KnowledgeItem, ResearchSession, Tag};
use chieko_research::ReportGenerator;
use chieko_store::{Db, MarkdownStorage, SessionRepo, StoreError, Vault};
use chrono::{DateTime, Utc};
use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use comfy_table::{Cell, CellAlignment, Table, presets::UTF8_FULL};
use kit_fsm::EventStore;
use kit_fsm_sqlite::SqliteEventStore;
use kit_memory_export::{
    BriefExporter, HookDecision, HookOutput, MemoryExporter, OkfExporter, RenderedFile,
    SessionProjection, SkillExporter, VerificationEntry, project, projection_sha256,
    write_atomic_if_changed,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// Argumentos de linha de comando.
#[derive(Debug, Parser)]
#[command(name = "chieko", version, about = "Chieko — Research Operating System")]
pub struct Cli {
    /// Saída em JSON (uma linha), para scripts.
    #[arg(long, global = true)]
    pub json: bool,
    /// Subcomando.
    #[command(subcommand)]
    pub command: Command,
}

/// Comandos de topo.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Base de conhecimento.
    Knowledge {
        /// Ação.
        #[command(subcommand)]
        action: KnowledgeCmd,
    },
    /// Sessões de pesquisa.
    Research {
        /// Ação.
        #[command(subcommand)]
        action: ResearchCmd,
    },
    /// Reconstrói o índice SQLite a partir do vault Markdown.
    Reindex,
    /// Memória exportável de uma execução do harness (ADR-015).
    Memory {
        /// Ação.
        #[command(subcommand)]
        action: MemoryCmd,
    },
}

/// `chieko knowledge …`
#[derive(Debug, Subcommand)]
pub enum KnowledgeCmd {
    /// Adiciona uma nota.
    Add {
        /// Título.
        title: String,
        /// Conteúdo (Markdown).
        content: String,
        /// Tags: `-t a -t b` ou `--tags a b`.
        #[arg(short, long, action = ArgAction::Append, num_args = 1..)]
        tags: Vec<String>,
        /// Resumo.
        #[arg(short, long)]
        summary: Option<String>,
    },
    /// Busca textual.
    Search {
        /// Texto da busca (nunca interpretado como sintaxe FTS).
        query: String,
        /// Máximo de resultados.
        #[arg(short, long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
    },
    /// Lista notas, mais recentes primeiro.
    List {
        /// Máximo de resultados.
        #[arg(short, long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
    },
}

/// `chieko research …`
#[derive(Debug, Subcommand)]
pub enum ResearchCmd {
    /// Cria uma sessão.
    New {
        /// Título.
        title: String,
        /// Descrição.
        #[arg(short, long)]
        description: Option<String>,
    },
    /// Lista as sessões.
    List,
    /// Gera o relatório Markdown.
    Report {
        /// Id da sessão (UUID).
        #[arg(value_parser = clap::value_parser!(Uuid))]
        session_id: Uuid,
        /// Grava em arquivo em vez de imprimir.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

/// `chieko memory …` — opera sobre o event log do harness (`harness-runs.db`).
#[derive(Debug, Subcommand)]
pub enum MemoryCmd {
    /// Exporta a memória da execução (OKF v0.3, Agent Skill, Brief).
    Export {
        /// Id da execução (UUID) no event log.
        #[arg(long, value_parser = clap::value_parser!(Uuid))]
        run_id: Uuid,
        /// Exportador(es) a executar.
        #[arg(long, value_enum, default_value_t = MemoryExporterKind::All)]
        exporter: MemoryExporterKind,
        /// Diretório raiz do bundle (relativo ao cwd se não for absoluto).
        #[arg(long)]
        out: PathBuf,
    },
    /// Registra uma verificação humana de um achado (promove o tier para human-reviewed).
    Verify {
        /// Id da execução (UUID) no event log.
        #[arg(long, value_parser = clap::value_parser!(Uuid))]
        run_id: Uuid,
        /// Chave do achado na projeção (ex.: `finding-1`).
        #[arg(long)]
        finding: String,
        /// Revisor; convenção do `VerificationEntry`: `human:<id>`, `process:<nome>`,
        /// `team:<nome>` ou `<produtor>/<versão>`.
        #[arg(long)]
        by: String,
    },
    /// Imprime o brief da execução (`< max-chars`, padrão 9000).
    Brief {
        /// Id da execução (UUID) no event log.
        #[arg(long, value_parser = clap::value_parser!(Uuid))]
        run_id: Uuid,
        /// Teto de caracteres do brief (o contrato do ADR-015 é < 9000).
        #[arg(long, default_value_t = 9000, value_parser = clap::value_parser!(u32).range(1..=9000))]
        max_chars: u32,
        /// Formato de saída.
        #[arg(long, value_enum, default_value_t = BriefFormat::Markdown)]
        format: BriefFormat,
    },
}

/// Exportadores disponíveis em `chieko memory export --exporter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MemoryExporterKind {
    /// Bundle OKF v0.3.
    Okf,
    /// `SKILL.md` (Agent Skills).
    Skill,
    /// Resumo curto (`brief.md`).
    Brief,
    /// Os três acima.
    All,
}

impl MemoryExporterKind {
    /// Ids estáveis dos exportadores selecionados (ordem determinística).
    fn ids(self) -> Vec<&'static str> {
        match self {
            Self::Okf => vec!["okf"],
            Self::Skill => vec!["skill"],
            Self::Brief => vec!["brief"],
            Self::All => vec!["okf", "skill", "brief"],
        }
    }
}

/// Formato do `chieko memory brief`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BriefFormat {
    /// Texto Markdown do brief.
    Markdown,
    /// JSON de `HookOutput` (para hook de sessão).
    ClaudeHook,
}

/// Falhas do CLI (mensagem em stderr, código de saída 1).
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// Configuração inválida.
    #[error("{0}")]
    Config(#[from] chieko_core::ConfigError),
    /// Falha de persistência.
    #[error("{0}")]
    Store(#[from] StoreError),
    /// Recurso inexistente.
    #[error("{0}")]
    NotFound(String),
    /// Falha de I/O (stdout, arquivo de saída).
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Falha ao exportar memória (renderização ou escrita atômica).
    #[error("{0}")]
    Memory(#[from] kit_memory_export::ExportError),
    /// Falha do log de eventos (`kit_fsm`).
    #[error("{0}")]
    EventLog(#[from] kit_fsm::StoreError),
    /// Dado auxiliar inválido (ex.: registro de verificações corrompido).
    #[error("{0}")]
    Data(String),
}

/// Executa o comando, escrevendo o resultado em `out`. `now` é o relógio (injetável).
///
/// # Errors
///
/// [`CliError`].
pub fn run(
    cli: &Cli,
    config: &ChiekoConfig,
    out: &mut dyn Write,
    now: DateTime<Utc>,
) -> Result<(), CliError> {
    config.ensure_dirs()?;
    // Uma única conexão por processo, compartilhada por vault e sessões (KB-9).
    let db = std::sync::Arc::new(Db::open(&config.db_path)?);
    let vault = Vault::new(
        MarkdownStorage::new(&config.vault_path)?,
        std::sync::Arc::clone(&db),
    );
    let sessions = SessionRepo::new(db);

    match &cli.command {
        Command::Knowledge { action } => knowledge(action, &vault, cli.json, out),
        Command::Research { action } => research(action, &sessions, cli.json, out, now),
        Command::Memory { action } => memory(action, config, cli.json, out, now),
        Command::Reindex => {
            let report = vault.reindex()?;
            if cli.json {
                writeln!(
                    out,
                    "{}",
                    json!({"indexed": report.indexed, "removed": report.removed,
                    "skipped": report.skipped, "failed": report.failed})
                )?;
            } else {
                writeln!(
                    out,
                    "Indexed {} · removed {} · skipped {} · failed {}",
                    report.indexed,
                    report.removed,
                    report.skipped.len(),
                    report.failed.len()
                )?;
                for (file, reason) in report.skipped.iter().chain(&report.failed) {
                    writeln!(out, "  {file}: {reason}")?;
                }
            }
            Ok(())
        }
    }
}

fn knowledge(
    cmd: &KnowledgeCmd,
    vault: &Vault,
    as_json: bool,
    out: &mut dyn Write,
) -> Result<(), CliError> {
    match cmd {
        KnowledgeCmd::Add {
            title,
            content,
            tags,
            summary,
        } => {
            let mut item = KnowledgeItem::new(title, content);
            item.summary = summary.clone();
            item.tags = tags.iter().map(Tag::new).collect();
            vault.add_item(&item)?;
            if as_json {
                writeln!(
                    out,
                    "{}",
                    json!({"id": item.id.to_string(), "title": item.title})
                )?;
            } else {
                writeln!(out, "✓ Added '{}' ({})", item.title, item.id)?;
            }
        }
        KnowledgeCmd::Search { query, limit } => {
            let items = vault.search(query, *limit as usize)?;
            if as_json {
                let rows: Vec<_> = items
                    .iter()
                    .map(|i| {
                        json!({"id": i.id.to_string(), "title": i.title,
                    "tags": i.tag_names().collect::<Vec<_>>()})
                    })
                    .collect();
                writeln!(out, "{}", json!(rows))?;
            } else if items.is_empty() {
                writeln!(out, "No results for '{query}'")?;
            } else {
                let mut table = table(&["ID", "Title", "Tags"]);
                for i in &items {
                    table.add_row(vec![
                        i.id.to_string(),
                        i.title.clone(),
                        i.tag_names().collect::<Vec<_>>().join(", "),
                    ]);
                }
                writeln!(out, "Search: {query}\n{table}")?;
            }
        }
        KnowledgeCmd::List { limit } => {
            let items = vault.list_items(0, *limit as usize)?;
            if as_json {
                let rows: Vec<_> = items
                    .iter()
                    .map(|i| {
                        json!({"id": i.id.to_string(), "title": i.title,
                    "updated_at": chieko_core::time::format_ts(i.updated_at)})
                    })
                    .collect();
                writeln!(out, "{}", json!(rows))?;
            } else if items.is_empty() {
                writeln!(out, "Vault is empty.")?;
            } else {
                let mut table = table(&["ID", "Title", "Updated"]);
                for i in &items {
                    table.add_row(vec![
                        short_id(i.id),
                        i.title.clone(),
                        i.updated_at.format("%Y-%m-%d").to_string(),
                    ]);
                }
                writeln!(out, "Knowledge Vault\n{table}")?;
            }
        }
    }
    Ok(())
}

fn research(
    cmd: &ResearchCmd,
    repo: &SessionRepo,
    as_json: bool,
    out: &mut dyn Write,
    now: DateTime<Utc>,
) -> Result<(), CliError> {
    match cmd {
        ResearchCmd::New { title, description } => {
            let mut session = ResearchSession::new(title);
            session.description = description.clone();
            repo.save(&session)?;
            if as_json {
                writeln!(
                    out,
                    "{}",
                    json!({"session_id": session.id.to_string(), "title": session.title})
                )?;
            } else {
                writeln!(
                    out,
                    "✓ Session '{}' created\n  ID: {}",
                    session.title, session.id
                )?;
            }
        }
        ResearchCmd::List => {
            let sessions = repo.list(None)?;
            if as_json {
                let rows: Vec<_> = sessions
                    .iter()
                    .map(|s| {
                        json!({"id": s.id.to_string(), "title": s.title,
                    "status": s.status.as_str(), "source_count": s.sources.len()})
                    })
                    .collect();
                writeln!(out, "{}", json!(rows))?;
            } else if sessions.is_empty() {
                writeln!(out, "No research sessions found.")?;
            } else {
                let mut table = table(&["ID", "Title", "Status", "Sources"]);
                for s in &sessions {
                    table.add_row(vec![
                        Cell::new(short_id(s.id)),
                        Cell::new(&s.title),
                        Cell::new(s.status.as_str()),
                        Cell::new(s.sources.len()).set_alignment(CellAlignment::Right),
                    ]);
                }
                writeln!(out, "Research Sessions\n{table}")?;
            }
        }
        ResearchCmd::Report { session_id, output } => {
            let session = repo
                .get(*session_id)?
                .ok_or_else(|| CliError::NotFound(format!("Session {session_id} not found")))?;
            let report = ReportGenerator.generate(&session, now);
            match output {
                Some(path) => {
                    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(path, &report)?;
                    if !as_json {
                        writeln!(out, "✓ Report written to {}", path.display())?;
                    }
                }
                // Markdown BRUTO: sem estilo, sem quebra de linha (CLI-2).
                None => writeln!(out, "{report}")?,
            }
        }
    }
    Ok(())
}

// ── memória exportável (ADR-015) ────────────────────────────────────────────────────────────

/// Nome do log de eventos do harness, ao lado de `db_path` (mesmo esquema do `chieko-mcp-harness`).
const RUNS_DB_FILE: &str = "harness-runs.db";
/// Registro CLI de verificações humanas (o `project()` do kit só lê verificações de eventos).
const VERIFICATIONS_FILE: &str = "harness-verifications.json";
/// Versão do arquivo de verificações.
const VERIFICATIONS_SCHEMA: &str = "chieko-memory-verifications/1";
/// Arquivo que guarda o hash da última projeção exportada (base do skip idempotente).
const HASH_FILE: &str = ".chieko-projection-hash";
/// Licença declarada nos bundles exportados. Não é configurável nesta entrega.
const EXPORT_LICENSE: &str = "CC-BY-4.0";

/// Arquivo de verificações por execução.
#[derive(Debug, Default, Serialize, Deserialize)]
struct VerificationFile {
    /// Versão do formato.
    #[serde(default)]
    schema: String,
    /// Execução → verificações, em ordem estável (`BTreeMap`).
    #[serde(default)]
    runs: BTreeMap<String, Vec<VerificationRecord>>,
}

/// Uma verificação registrada pelo CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct VerificationRecord {
    /// Chave do achado verificado (ex.: `finding-1`).
    finding: String,
    /// Entrada compatível com [`VerificationEntry`].
    verification: VerificationEntry,
}

fn runs_db_path(config: &ChiekoConfig) -> PathBuf {
    config.db_path.with_file_name(RUNS_DB_FILE)
}

fn verifications_path(config: &ChiekoConfig) -> PathBuf {
    config.db_path.with_file_name(VERIFICATIONS_FILE)
}

fn load_verification_file(path: &Path) -> Result<VerificationFile, CliError> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| CliError::Data(format!("{}: {error}", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(VerificationFile {
            schema: VERIFICATIONS_SCHEMA.to_owned(),
            runs: BTreeMap::new(),
        }),
        Err(error) => Err(CliError::Io(error)),
    }
}

fn save_verification_file(path: &Path, file: &VerificationFile) -> Result<(), CliError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(file)
        .map_err(|error| CliError::Data(format!("serializar verificações: {error}")))?;
    fs::write(path, format!("{text}\n"))?;
    Ok(())
}

/// Carrega a projeção de uma execução do event log, já com as verificações registradas pelo CLI.
fn load_projection(config: &ChiekoConfig, run_id: Uuid) -> Result<SessionProjection, CliError> {
    let run = run_id.to_string();
    let store = SqliteEventStore::open(runs_db_path(config))?;
    let events = store.load(&run)?;
    if events.is_empty() {
        return Err(CliError::NotFound(format!(
            "Run {run} not found in {}",
            runs_db_path(config).display()
        )));
    }
    let upto_seq = events.iter().map(|(seq, _)| *seq).fold(0, u64::max);
    let mut projection = project(&events, upto_seq);

    // Verificações humanas registradas por `chieko memory verify` (o `project()` só lê
    // verificações embutidas em `IterationCompleted`).
    let file = load_verification_file(&verifications_path(config))?;
    for record in file.runs.get(&run).into_iter().flatten() {
        let entry = record.verification.clone();
        if !projection.verifications.contains(&entry) {
            projection.verifications.push(entry);
        }
    }
    projection
        .verifications
        .sort_by(|left, right| left.at.cmp(&right.at).then_with(|| left.by.cmp(&right.by)));
    // Recalcular o hash com as verificações incluídas (mesma convenção do `project()`).
    projection.snapshot_sha256 = String::new();
    projection.snapshot_sha256 = projection_sha256(&projection);
    Ok(projection)
}

fn render_export(
    kind: MemoryExporterKind,
    out_dir: &Path,
    projection: &SessionProjection,
) -> Result<Vec<RenderedFile>, CliError> {
    let out_text = out_dir.to_string_lossy().into_owned();
    let okf = OkfExporter::new(format!("{out_text}/okf"), EXPORT_LICENSE);
    let skill = SkillExporter::new("skills", EXPORT_LICENSE);
    let brief = BriefExporter::default();

    let exporters: Vec<&dyn MemoryExporter> = kind
        .ids()
        .into_iter()
        .filter_map(|id| match id {
            "okf" => Some(&okf as &dyn MemoryExporter),
            "skill" => Some(&skill as &dyn MemoryExporter),
            "brief" => Some(&brief as &dyn MemoryExporter),
            _ => None,
        })
        .collect();

    let mut files: Vec<RenderedFile> = Vec::new();
    for exporter in exporters {
        for file in exporter.render(projection)? {
            if files
                .iter()
                .any(|existing| existing.rel_path == file.rel_path)
            {
                return Err(CliError::Data(format!(
                    "exportadores geraram o mesmo caminho '{}'",
                    file.rel_path
                )));
            }
            files.push(file);
        }
    }
    files.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    Ok(files)
}

fn read_current_hash(out_dir: &Path) -> String {
    fs::read_to_string(out_dir.join(HASH_FILE))
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

fn memory(
    cmd: &MemoryCmd,
    config: &ChiekoConfig,
    as_json: bool,
    out: &mut dyn Write,
    now: DateTime<Utc>,
) -> Result<(), CliError> {
    match cmd {
        MemoryCmd::Export {
            run_id,
            exporter,
            out: out_dir,
        } => {
            let projection = load_projection(config, *run_id)?;
            let mut files = render_export(*exporter, out_dir, &projection)?;
            let new_hash = projection.snapshot_sha256.clone();
            files.push(RenderedFile::new(
                HASH_FILE,
                format!("{new_hash}\n").into_bytes(),
            ));

            let current_hash = read_current_hash(out_dir);
            let written = write_atomic_if_changed(out_dir, &files, &current_hash, &new_hash)?;
            let paths: Vec<String> = files
                .iter()
                .filter(|file| file.rel_path != HASH_FILE)
                .map(|file| file.rel_path.clone())
                .collect();

            if as_json {
                writeln!(
                    out,
                    "{}",
                    json!({
                        "run_id": run_id.to_string(),
                        "exporter": exporter.ids(),
                        "out": out_dir.display().to_string(),
                        "projection_sha256": new_hash,
                        "written": written,
                        "files": paths,
                    })
                )?;
            } else if written {
                writeln!(
                    out,
                    "✓ Exported {} file(s) to {} ({})",
                    paths.len(),
                    out_dir.display(),
                    exporter.ids().join(",")
                )?;
                writeln!(out, "  projection {new_hash}")?;
            } else {
                writeln!(
                    out,
                    "Up to date: {} already matches projection {new_hash}",
                    out_dir.display()
                )?;
            }
            Ok(())
        }
        MemoryCmd::Verify {
            run_id,
            finding,
            by,
        } => {
            let reviewer = by.trim();
            if reviewer.is_empty() {
                return Err(CliError::Data("--by não pode ser vazio".to_owned()));
            }
            let projection = load_projection(config, *run_id)?;
            if !projection.findings.contains_key(finding) {
                return Err(CliError::NotFound(format!(
                    "Finding '{finding}' not found in run {run_id}"
                )));
            }

            let run = run_id.to_string();
            let path = verifications_path(config);
            let mut file = load_verification_file(&path)?;
            file.schema = VERIFICATIONS_SCHEMA.to_owned();
            let record = VerificationRecord {
                finding: finding.clone(),
                verification: VerificationEntry {
                    by: reviewer.to_owned(),
                    at: now,
                },
            };
            let total = {
                let entries = file.runs.entry(run.clone()).or_default();
                if !entries.contains(&record) {
                    entries.push(record.clone());
                    entries.sort_by(|left, right| {
                        left.verification
                            .at
                            .cmp(&right.verification.at)
                            .then_with(|| left.verification.by.cmp(&right.verification.by))
                            .then_with(|| left.finding.cmp(&right.finding))
                    });
                }
                entries.len()
            };
            save_verification_file(&path, &file)?;

            if as_json {
                writeln!(
                    out,
                    "{}",
                    json!({
                        "run_id": run,
                        "finding": record.finding,
                        "by": record.verification.by,
                        "at": record.verification.at.to_rfc3339(),
                        "tier": "human-reviewed",
                        "verifications": total,
                    })
                )?;
            } else {
                writeln!(
                    out,
                    "✓ Verified '{}' in run {run} by {} (tier: human-reviewed)",
                    record.finding, record.verification.by
                )?;
            }
            Ok(())
        }
        MemoryCmd::Brief {
            run_id,
            max_chars,
            format,
        } => {
            let projection = load_projection(config, *run_id)?;
            let limit = usize::try_from(*max_chars)
                .map_err(|error| CliError::Data(format!("--max-chars inválido: {error}")))?;
            let rendered = BriefExporter::new(limit).render(&projection)?;
            let brief = rendered
                .iter()
                .find(|file| file.rel_path == "brief.md")
                .map(|file| file.as_str().to_owned())
                .unwrap_or_default();

            match format {
                BriefFormat::Markdown if !as_json => {
                    writeln!(out, "{brief}")?;
                }
                BriefFormat::Markdown => {
                    writeln!(
                        out,
                        "{}",
                        json!({
                            "run_id": run_id.to_string(),
                            "max_chars": max_chars,
                            "format": "markdown",
                            "chars": brief.chars().count(),
                            "brief": brief,
                        })
                    )?;
                }
                BriefFormat::ClaudeHook => {
                    // Compromisso documentado: `HookOutput` só tem `decision`/`reason`, então o
                    // brief viaja em `reason` e a decisão fica em `continue`.
                    let output = HookOutput {
                        decision: HookDecision::Continue,
                        reason: Some(brief),
                    };
                    writeln!(
                        out,
                        "{}",
                        serde_json::to_string(&output).map_err(|error| CliError::Data(format!(
                            "serializar HookOutput: {error}"
                        )))?
                    )?;
                }
            }
            Ok(())
        }
    }
}

fn table(header: &[&str]) -> Table {
    let mut table = Table::new();
    table.load_style(UTF8_FULL).set_header(header.to_vec());
    table
}

fn short_id(id: Uuid) -> String {
    id.to_string().chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn config(dir: &tempfile::TempDir) -> ChiekoConfig {
        ChiekoConfig {
            vault_path: dir.path().join("vault"),
            db_path: dir.path().join("chieko.db"),
            obsidian_vault_path: None,
            read_only: false,
            allow_private_hosts: false,
        }
    }

    fn exec(dir: &tempfile::TempDir, args: &[&str]) -> Result<String, CliError> {
        let cli =
            Cli::try_parse_from(std::iter::once("chieko").chain(args.iter().copied())).unwrap();
        let mut out = Vec::new();
        run(
            &cli,
            &config(dir),
            &mut out,
            Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap(),
        )?;
        Ok(String::from_utf8(out).unwrap())
    }

    #[test]
    fn tags_accept_both_spellings_cli0() {
        for args in [
            [
                "knowledge",
                "add",
                "T",
                "C",
                "--tags",
                "mcp",
                "ai",
                "--summary",
                "s",
            ]
            .as_slice(),
            ["knowledge", "add", "T", "C", "-t", "mcp", "-t", "ai"].as_slice(),
        ] {
            let Command::Knowledge {
                action: KnowledgeCmd::Add { tags, .. },
            } = Cli::try_parse_from(std::iter::once("chieko").chain(args.iter().copied()))
                .unwrap()
                .command
            else {
                panic!("comando inesperado")
            };
            assert_eq!(tags, ["mcp", "ai"]);
        }
    }

    #[test]
    fn usage_errors_are_rejected_by_the_parser_cli4_cli6() {
        for bad in [
            vec!["research", "report", "nao-e-uuid"],
            vec!["knowledge", "list", "--limit", "0"],
            vec!["knowledge", "list", "--limit", "-1"],
            vec!["knowledge", "search"],
        ] {
            assert!(
                Cli::try_parse_from(std::iter::once("chieko").chain(bad.iter().copied())).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn knowledge_add_search_list_text_and_json() {
        let dir = tempfile::tempdir().unwrap();
        let added = exec(
            &dir,
            &[
                "knowledge",
                "add",
                "Guia [red]Rust[/red]",
                "Ownership e borrowing",
                "-t",
                "rust",
            ],
        )
        .unwrap();
        assert!(
            added.starts_with("✓ Added 'Guia [red]Rust[/red]' ("),
            "{added}"
        ); // CLI-1: literal

        let found = exec(&dir, &["knowledge", "search", "ownership"]).unwrap();
        assert!(
            found.contains("Search: ownership")
                && found.contains("Guia [red]Rust[/red]")
                && found.contains("rust")
        );
        assert_eq!(
            exec(&dir, &["knowledge", "search", "inexistente"]).unwrap(),
            "No results for 'inexistente'\n"
        );
        assert!(exec(&dir, &["knowledge", "search", "C++"]).is_ok(), "KB-1");

        let listing = exec(&dir, &["knowledge", "list"]).unwrap();
        assert!(
            listing.starts_with("Knowledge Vault\n") && listing.contains("Updated"),
            "{listing}"
        );
        let json: serde_json::Value =
            serde_json::from_str(&exec(&dir, &["--json", "knowledge", "list"]).unwrap()).unwrap();
        assert_eq!(json[0]["title"], "Guia [red]Rust[/red]");
    }

    #[test]
    fn empty_vault_message() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            exec(&dir, &["knowledge", "list"]).unwrap(),
            "Vault is empty.\n"
        );
        assert_eq!(
            exec(&dir, &["research", "list"]).unwrap(),
            "No research sessions found.\n"
        );
    }

    #[test]
    fn research_flow_and_raw_report_cli2_cli3() {
        let dir = tempfile::tempdir().unwrap();
        let created = exec(&dir, &["--json", "research", "new", "Rust", "-d", "desc"]).unwrap();
        let id = serde_json::from_str::<serde_json::Value>(&created).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let listing = exec(&dir, &["research", "list"]).unwrap();
        assert!(
            listing.contains("Research Sessions")
                && listing.contains("Rust")
                && listing.contains("active")
        );

        let report = exec(&dir, &["research", "report", &id]).unwrap();
        assert!(
            report.starts_with("# Research Report: Rust\n\n> Generated: 2025-01-01 00:00 UTC\n")
        );
        assert!(report.contains(&format!("*Session ID: {id}*")));
        assert!(!report.contains('\u{1b}'), "sem códigos ANSI");

        let missing = exec(&dir, &["research", "report", &Uuid::new_v4().to_string()]).unwrap_err();
        assert!(
            matches!(missing, CliError::NotFound(_)),
            "CLI-3: vira exit ≠ 0 no main"
        );
    }

    #[test]
    fn report_can_be_written_to_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let created = exec(&dir, &["--json", "research", "new", "S"]).unwrap();
        let id = serde_json::from_str::<serde_json::Value>(&created).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let target = dir.path().join("out/relatorio.md");
        let msg = exec(
            &dir,
            &["research", "report", &id, "-o", target.to_str().unwrap()],
        )
        .unwrap();
        assert!(msg.starts_with("✓ Report written to "));
        assert!(
            fs::read_to_string(target)
                .unwrap()
                .starts_with("# Research Report: S")
        );
    }

    #[test]
    fn reindex_recovers_search_after_losing_the_db() {
        let dir = tempfile::tempdir().unwrap();
        exec(&dir, &["knowledge", "add", "Persistente", "conteúdo único"]).unwrap();
        for entry in fs::read_dir(dir.path()).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with("chieko.db") {
                fs::remove_file(entry.path()).unwrap();
            }
        }
        assert_eq!(
            exec(&dir, &["knowledge", "search", "único"]).unwrap(),
            "No results for 'único'\n"
        );
        assert!(
            exec(&dir, &["reindex"])
                .unwrap()
                .starts_with("Indexed 1 · removed 0")
        );
        assert!(
            exec(&dir, &["knowledge", "search", "único"])
                .unwrap()
                .contains("Persistente")
        );
    }

    // ── memória exportável (ADR-015) ──────────────────────────────────────────────────────

    fn append_event(store: &mut SqliteEventStore, run: &str, event: serde_json::Value) {
        store.append(run, &event).unwrap();
    }

    /// Cria `harness-runs.db` no diretório do config com uma sessão de 1 iteração.
    fn seed_run(dir: &tempfile::TempDir, run: Uuid) -> String {
        let mut store = SqliteEventStore::open(dir.path().join(RUNS_DB_FILE)).unwrap();
        let run_key = run.to_string();
        append_event(
            &mut store,
            &run_key,
            json!({
                "type": "started",
                "session_id": run_key,
                "question": "Como ranquear FTS5?",
                "at": "2026-12-09T14:00:00Z"
            }),
        );
        append_event(
            &mut store,
            &run_key,
            json!({
                "type": "iteration_completed",
                "iteration": 1,
                "is_final": true,
                "at": "2026-12-09T14:30:00Z",
                "upto_seq": 2,
                "findings": [{
                    "key": "finding-1",
                    "rank": 1,
                    "first_seen_seq": 2,
                    "question": "Como ranquear?",
                    "answer": "Use bm25().",
                    "confidence": "high",
                    "citations": ["s-1"],
                    "gaps": [],
                    "decisions": [],
                    "next_steps": ["Testar pesos"]
                }],
                "sources": [{
                    "id": "s-1",
                    "resource": "https://example.com/fts5",
                    "title": "SQLite FTS5"
                }],
                "verifications": []
            }),
        );
        run_key
    }

    fn read_bundle(dir: &std::path::Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in fs::read_dir(&current).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path
                        .strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, fs::read_to_string(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn memory_export_writes_okf_bundle_and_reports_json() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let out_dir = dir.path().join("bundle");
        let out_str = out_dir.display().to_string();

        let text = exec(
            &dir,
            &[
                "memory",
                "export",
                "--run-id",
                &run.to_string(),
                "--exporter",
                "okf",
                "--out",
                &out_str,
                "--json",
            ],
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["written"], json!(true));
        let files: Vec<String> = value["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap().to_owned())
            .collect();
        assert!(files.iter().any(|f| f == "index.md"), "files: {files:?}");
        assert!(
            files.iter().any(|f| f.ends_with("iter-001.md")),
            "files: {files:?}"
        );
        assert_eq!(value["exporter"], json!(["okf"]));
        assert!(out_dir.join("index.md").exists());
        assert!(out_dir.join(HASH_FILE).exists());
    }

    #[test]
    fn memory_export_is_idempotent_and_skips_when_hash_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let out_dir = dir.path().join("bundle");
        let run_s = run.to_string();
        let out_s = out_dir.display().to_string();
        let args = [
            "memory",
            "export",
            "--run-id",
            &run_s,
            "--exporter",
            "all",
            "--out",
            &out_s,
            "--json",
        ];

        let first: serde_json::Value = serde_json::from_str(&exec(&dir, &args).unwrap()).unwrap();
        assert_eq!(first["written"], json!(true));
        let before = read_bundle(&out_dir);

        let second: serde_json::Value = serde_json::from_str(&exec(&dir, &args).unwrap()).unwrap();
        assert_eq!(second["written"], json!(false));
        assert_eq!(second["projection_sha256"], first["projection_sha256"]);
        assert_eq!(
            read_bundle(&out_dir),
            before,
            "segunda execução não reescreve"
        );
    }

    #[test]
    fn memory_export_all_produces_okf_skill_and_brief() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let out_dir = dir.path().join("bundle");
        exec(
            &dir,
            &[
                "memory",
                "export",
                "--run-id",
                &run.to_string(),
                "--exporter",
                "all",
                "--out",
                &out_dir.display().to_string(),
            ],
        )
        .unwrap();

        let paths: Vec<String> = read_bundle(&out_dir).into_iter().map(|(p, _)| p).collect();
        assert!(paths.iter().any(|p| p == "index.md"));
        assert!(
            paths.iter().any(|p| p.ends_with("/SKILL.md")),
            "paths: {paths:?}"
        );
        assert!(paths.iter().any(|p| p == "brief.md"), "paths: {paths:?}");
    }

    #[test]
    fn memory_verify_persists_entry_and_promotes_tier_in_okf() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let run_s = run.to_string();

        let text = exec(
            &dir,
            &[
                "memory",
                "verify",
                "--run-id",
                &run_s,
                "--finding",
                "finding-1",
                "--by",
                "human:ana",
                "--json",
            ],
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["finding"], json!("finding-1"));
        assert_eq!(value["by"], json!("human:ana"));
        assert_eq!(value["tier"], json!("human-reviewed"));
        assert_eq!(value["at"], json!("2025-01-01T00:00:00+00:00"));

        // O registro fica no sidecar, compatível com `VerificationEntry`.
        let sidecar = fs::read_to_string(dir.path().join(VERIFICATIONS_FILE)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&sidecar).unwrap();
        assert_eq!(
            parsed["runs"][&run_s][0]["verification"]["by"],
            json!("human:ana")
        );

        // E aparece no bundle OKF exportado.
        let out_dir = dir.path().join("bundle");
        exec(
            &dir,
            &[
                "memory",
                "export",
                "--run-id",
                &run_s,
                "--exporter",
                "okf",
                "--out",
                &out_dir.display().to_string(),
            ],
        )
        .unwrap();
        let iter = read_bundle(&out_dir)
            .into_iter()
            .find(|(path, _)| path.contains("iter-001.md"))
            .expect("iteração exportada");
        assert!(iter.1.contains("human:ana"), "frontmatter: {}", iter.1);
    }

    #[test]
    fn memory_verify_is_idempotent_for_the_same_reviewer_and_clock() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let run_s = run.to_string();
        let args = [
            "memory",
            "verify",
            "--run-id",
            &run_s,
            "--finding",
            "finding-1",
            "--by",
            "human:ana",
            "--json",
        ];
        let first: serde_json::Value = serde_json::from_str(&exec(&dir, &args).unwrap()).unwrap();
        let second: serde_json::Value = serde_json::from_str(&exec(&dir, &args).unwrap()).unwrap();
        assert_eq!(first["verifications"], json!(1));
        assert_eq!(second["verifications"], json!(1));
    }

    #[test]
    fn memory_verify_rejects_unknown_finding_and_blank_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let run_s = run.to_string();

        let unknown = exec(
            &dir,
            &[
                "memory",
                "verify",
                "--run-id",
                &run_s,
                "--finding",
                "finding-9",
                "--by",
                "human:ana",
            ],
        )
        .unwrap_err();
        assert!(
            matches!(unknown, CliError::NotFound(_)),
            "erro: {unknown:?}"
        );

        let blank = exec(
            &dir,
            &[
                "memory",
                "verify",
                "--run-id",
                &run_s,
                "--finding",
                "finding-1",
                "--by",
                "  ",
            ],
        )
        .unwrap_err();
        assert!(matches!(blank, CliError::Data(_)), "erro: {blank:?}");
    }

    #[test]
    fn memory_commands_fail_clearly_for_unknown_run() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let run_s = run.to_string();

        for args in [
            vec!["memory", "export", "--run-id", &run_s, "--out", "x"],
            vec!["memory", "brief", "--run-id", &run_s],
            vec![
                "memory",
                "verify",
                "--run-id",
                &run_s,
                "--finding",
                "f",
                "--by",
                "human:x",
            ],
        ] {
            let error = exec(&dir, &args).unwrap_err();
            assert!(matches!(error, CliError::NotFound(_)), "erro: {error:?}");
        }
    }

    #[test]
    fn memory_brief_markdown_respects_max_chars() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let run_s = run.to_string();

        let text = exec(
            &dir,
            &["memory", "brief", "--run-id", &run_s, "--max-chars", "200"],
        )
        .unwrap();
        assert!(text.chars().count() <= 201, "len={}", text.chars().count());
        assert!(text.contains("<chieko-memory>"), "texto: {text}");

        let default = exec(&dir, &["memory", "brief", "--run-id", &run_s]).unwrap();
        assert!(default.chars().count() < 9000);
        assert!(default.contains("Como ranquear FTS5?"), "texto: {default}");
    }

    #[test]
    fn memory_brief_claude_hook_emits_hook_output_json() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);

        let text = exec(
            &dir,
            &[
                "memory",
                "brief",
                "--run-id",
                &run.to_string(),
                "--format",
                "claude-hook",
            ],
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["decision"], json!("continue"));
        let reason = value["reason"].as_str().expect("reason com o brief");
        assert!(reason.contains("<chieko-memory>"), "reason: {reason}");
        assert_eq!(
            value.as_object().map(|o| o.len()),
            Some(2),
            "HookOutput só tem decision/reason"
        );
    }

    #[test]
    fn memory_brief_json_wraps_the_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);

        let text = exec(
            &dir,
            &["memory", "brief", "--run-id", &run.to_string(), "--json"],
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["format"], json!("markdown"));
        assert!(value["chars"].as_u64().unwrap() < 9000);
        assert!(value["brief"].as_str().unwrap().contains("<chieko-memory>"));
    }

    #[test]
    fn memory_brief_rejects_out_of_contract_max_chars() {
        assert!(
            Cli::try_parse_from([
                "chieko",
                "memory",
                "brief",
                "--run-id",
                &Uuid::new_v4().to_string(),
                "--max-chars",
                "9001",
            ])
            .is_err(),
            "o contrato do ADR-015 é < 9000 chars"
        );
    }

    #[test]
    fn memory_text_output_is_stable() {
        let dir = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        seed_run(&dir, run);
        let run_s = run.to_string();
        let out_dir = dir.path().join("bundle");
        let out_s = out_dir.display().to_string();

        let exported = exec(
            &dir,
            &[
                "memory",
                "export",
                "--run-id",
                &run_s,
                "--exporter",
                "okf",
                "--out",
                &out_s,
            ],
        )
        .unwrap();
        assert!(exported.starts_with("✓ Exported "), "saída: {exported}");
        assert!(exported.contains("(okf)"), "saída: {exported}");
        assert!(exported.contains("  projection "), "saída: {exported}");

        let again = exec(
            &dir,
            &[
                "memory",
                "export",
                "--run-id",
                &run_s,
                "--exporter",
                "okf",
                "--out",
                &out_s,
            ],
        )
        .unwrap();
        assert!(again.starts_with("Up to date: "), "saída: {again}");

        let verified = exec(
            &dir,
            &[
                "memory",
                "verify",
                "--run-id",
                &run_s,
                "--finding",
                "finding-1",
                "--by",
                "human:ana",
            ],
        )
        .unwrap();
        assert_eq!(
            verified,
            format!("✓ Verified 'finding-1' in run {run_s} by human:ana (tier: human-reviewed)\n")
        );
    }
}
