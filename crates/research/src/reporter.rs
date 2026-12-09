//! Relatório Markdown de uma sessão (porta byte a byte de `reporter.py`).

use chieko_core::ResearchSession;
use chrono::{DateTime, Utc};

use crate::citations::{CitationStyle, CitationTracker};

/// Gera relatórios. Sem estado; o relógio entra como argumento (reprodutível).
#[derive(Debug, Clone, Copy, Default)]
pub struct ReportGenerator;

impl ReportGenerator {
    /// Relatório completo. `now` só aparece na linha `> Generated:`.
    ///
    /// Igual ao Python, inclusive os cabeçalhos `##` dentro das notas (RE-2: melhoria adiada) e a
    /// data `accessed` na timezone armazenada, sem conversão.
    #[must_use]
    pub fn generate(&self, session: &ResearchSession, now: DateTime<Utc>) -> String {
        let mut tracker = CitationTracker::new();
        for source in &session.sources {
            tracker.add_source(source);
        }

        let mut lines: Vec<String> = vec![
            format!("# Research Report: {}", session.title),
            String::new(),
            format!("> Generated: {}", now.format("%Y-%m-%d %H:%M UTC")),
            format!("> Status: {}", session.status.title_case()),
            String::new(),
        ];

        if let Some(description) = session.description.as_deref().filter(|d| !d.is_empty()) {
            lines.extend([
                "## Overview".to_owned(),
                String::new(),
                description.to_owned(),
                String::new(),
            ]);
        }
        if !session.tags.is_empty() {
            let tags: Vec<String> = session
                .tags
                .iter()
                .map(|t| format!("`{}`", t.name))
                .collect();
            lines.extend([format!("**Tags:** {}", tags.join(" ")), String::new()]);
        }
        if !session.notes.is_empty() {
            lines.extend([
                "## Research Notes".to_owned(),
                String::new(),
                session.notes.clone(),
                String::new(),
            ]);
        }
        if !session.sources.is_empty() {
            lines.extend(["## Sources Collected".to_owned(), String::new()]);
            for (index, source) in session.sources.iter().enumerate() {
                let url = source.url.as_deref().filter(|u| !u.is_empty());
                let url_part = url.map(|u| format!(" — [{u}]({u})")).unwrap_or_default();
                lines.push(format!(
                    "{}. **{}**{url_part} *(accessed {})*",
                    index + 1,
                    source.title,
                    source.accessed_at.format("%Y-%m-%d"),
                ));
            }
            lines.extend([
                String::new(),
                tracker.format_bibliography(CitationStyle::Apa),
            ]);
        }
        lines.extend([
            String::new(),
            "---".to_owned(),
            format!("*Session ID: {}*", session.id),
        ]);
        lines.join("\n")
    }

    /// Resumo curto.
    #[must_use]
    pub fn generate_summary(&self, session: &ResearchSession) -> String {
        let tags = if session.tags.is_empty() {
            "none".to_owned()
        } else {
            session
                .tags
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let description = session
            .description
            .as_deref()
            .filter(|d| !d.is_empty())
            .unwrap_or("No description provided.");
        format!(
            "# {} — Summary\n\n**Status:** {}\n**Tags:** {tags}\n**Sources:** {}\n\n{description}",
            session.title,
            session.status.as_str(),
            session.sources.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chieko_core::{ResearchSessionStatus, Source, Tag};
    use chrono::TimeZone;
    use uuid::Uuid;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2025, 3, 9, 14, 5, 59).unwrap()
    }

    fn full_session() -> ResearchSession {
        let mut s = ResearchSession::new("Rust em Produção");
        s.id = Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap();
        s.description = Some("Como adotar Rust.".into());
        s.status = ResearchSessionStatus::Completed;
        s.tags = vec![Tag::new("rust"), Tag::new("prod")];
        s.notes = "\n\n## 2025-01-01T00:00:00+00:00\nPrimeira nota".into();
        let mut src = Source::new("Rust Book");
        src.url = Some("https://doc.rust-lang.org/book/".into());
        src.author = Some("Klabnik".into());
        src.accessed_at = Utc.with_ymd_and_hms(2025, 2, 3, 23, 59, 0).unwrap();
        s.sources.push(src);
        s
    }

    #[test]
    fn full_report_matches_the_python_layout_exactly() {
        let expected = "\
# Research Report: Rust em Produção

> Generated: 2025-03-09 14:05 UTC
> Status: Completed

## Overview

Como adotar Rust.

**Tags:** `rust` `prod`

## Research Notes



## 2025-01-01T00:00:00+00:00
Primeira nota

## Sources Collected

1. **Rust Book** — [https://doc.rust-lang.org/book/](https://doc.rust-lang.org/book/) *(accessed 2025-02-03)*

## References

1. Klabnik (n.d.). *Rust Book*. Retrieved from https://doc.rust-lang.org/book/

---
*Session ID: 11111111-2222-4333-8444-555555555555*";
        assert_eq!(ReportGenerator.generate(&full_session(), now()), expected);
    }

    #[test]
    fn minimal_report_has_header_and_footer_only() {
        let mut s = ResearchSession::new("Vazio");
        s.id = Uuid::nil();
        assert_eq!(
            ReportGenerator.generate(&s, now()),
            "# Research Report: Vazio\n\n> Generated: 2025-03-09 14:05 UTC\n> Status: Active\n\n\n---\n*Session ID: 00000000-0000-0000-0000-000000000000*"
        );
    }

    #[test]
    fn report_is_reproducible_for_the_same_clock() {
        let s = full_session();
        assert_eq!(
            ReportGenerator.generate(&s, now()),
            ReportGenerator.generate(&s, now())
        );
        assert_ne!(
            ReportGenerator.generate(&s, now()),
            ReportGenerator.generate(&s, now() + chrono::Duration::minutes(1))
        );
    }

    #[test]
    fn summary_matches_python() {
        let s = full_session();
        assert_eq!(
            ReportGenerator.generate_summary(&s),
            "# Rust em Produção — Summary\n\n**Status:** completed\n**Tags:** rust, prod\n**Sources:** 1\n\nComo adotar Rust."
        );
        let bare = ResearchSession::new("X");
        assert_eq!(
            ReportGenerator.generate_summary(&bare),
            "# X — Summary\n\n**Status:** active\n**Tags:** none\n**Sources:** 0\n\nNo description provided."
        );
    }
}
