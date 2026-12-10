//! CLI do Chieko. Contrato: `docs/rust-migration/handoff-08-apps-cli-web.md` §2.
//!
//! Correções deliberadas: CLI-0 (`--tags a b` **e** `-t a -t b`), CLI-1 (texto literal, sem
//! "markup"), CLI-2 (`report` imprime Markdown **bruto**), CLI-3 (sessão inexistente → stderr e
//! código ≠ 0), CLI-4 (UUID inválido é erro de uso), CLI-6 (`--limit` ≥ 1). Novo: `--json` e
//! `reindex` (KB-3).

use std::{fs, io::Write, path::PathBuf};

use chieko_core::{ChiekoConfig, KnowledgeItem, ResearchSession, Tag};
use chieko_research::ReportGenerator;
use chieko_store::{Db, MarkdownStorage, SessionRepo, StoreError, Vault};
use chrono::{DateTime, Utc};
use clap::{ArgAction, Parser, Subcommand};
use comfy_table::{Cell, CellAlignment, Table, presets::UTF8_FULL};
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
}
