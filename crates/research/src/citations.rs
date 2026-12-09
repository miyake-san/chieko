//! Chaves de citação e bibliografia (porta de `citations.py`).

use chieko_core::Source;
use chrono::Datelike;
use indexmap::IndexMap;

/// Estilo da bibliografia. Qualquer valor diferente de `apa` cai em [`CitationStyle::Plain`],
/// como no Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CitationStyle {
    /// `1. Autor (2024). *Título*. Retrieved from URL`
    #[default]
    Apa,
    /// `1. Título <URL>`
    Plain,
}

impl CitationStyle {
    /// `"apa"` → `Apa`; qualquer outro texto → `Plain`.
    #[must_use]
    pub fn parse(style: &str) -> Self {
        if style == "apa" {
            Self::Apa
        } else {
            Self::Plain
        }
    }
}

/// Acompanha fontes e gera chaves únicas. Usa [`IndexMap`]: a ordem de inserção define a
/// numeração da bibliografia (um `HashMap` a embaralharia).
#[derive(Debug, Clone, Default)]
pub struct CitationTracker {
    sources: IndexMap<String, Source>,
}

impl CitationTracker {
    /// Tracker vazio.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adiciona a fonte e devolve a chave. Idempotente para o mesmo `id`; colisões entre ids
    /// diferentes ganham sufixo `_2`, `_3`…
    pub fn add_source(&mut self, source: &Source) -> String {
        let base = make_key(source);
        let mut key = base.clone();
        let mut counter = 2;
        while self
            .sources
            .get(&key)
            .is_some_and(|existing| existing.id != source.id)
        {
            key = format!("{base}_{counter}");
            counter += 1;
        }
        self.sources.insert(key.clone(), source.clone());
        key
    }

    /// Fonte pela chave.
    #[must_use]
    pub fn get_citation(&self, key: &str) -> Option<&Source> {
        self.sources.get(key)
    }

    /// Fontes na ordem de inserção.
    pub fn list_sources(&self) -> impl Iterator<Item = &Source> {
        self.sources.values()
    }

    /// `## References\n` + uma linha por fonte, unidos por `\n`.
    #[must_use]
    pub fn format_bibliography(&self, style: CitationStyle) -> String {
        let mut lines = vec!["## References\n".to_owned()];
        for (index, source) in self.sources.values().enumerate() {
            let n = index + 1;
            lines.push(match style {
                CitationStyle::Apa => format_apa(n, source),
                CitationStyle::Plain => format_plain(n, source),
            });
        }
        lines.join("\n")
    }
}

/// Primeira palavra do autor (ou, sem autor utilizável, do título), minúscula, + ano.
///
/// Corrige RE-12: autor/título só com espaços eram "truthy" no Python e davam `IndexError`;
/// aqui contam como ausentes.
fn make_key(source: &Source) -> String {
    let first_word = |text: &str| text.split_whitespace().next().map(str::to_lowercase);
    let mut parts: Vec<String> = Vec::new();
    if let Some(word) = source
        .author
        .as_deref()
        .and_then(first_word)
        .or_else(|| first_word(&source.title))
    {
        parts.push(word);
    }
    if let Some(published) = source.published_at {
        parts.push(published.year().to_string());
    }
    if parts.is_empty() {
        return source.id.to_string().chars().take(8).collect();
    }
    parts.join("_")
}

fn format_apa(index: usize, source: &Source) -> String {
    let author = source
        .author
        .as_deref()
        .filter(|a| !a.is_empty())
        .unwrap_or("Unknown");
    let year = source
        .published_at
        .map_or_else(|| "(n.d.)".to_owned(), |p| format!("({})", p.year()));
    let url = source
        .url
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| format!(" Retrieved from {u}"));
    format!(
        "{index}. {author} {year}. *{}*.{}",
        source.title,
        url.unwrap_or_default()
    )
}

fn format_plain(index: usize, source: &Source) -> String {
    let url = source
        .url
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| format!(" <{u}>"));
    format!("{index}. {}{}", source.title, url.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn src(title: &str, author: Option<&str>, year: Option<i32>) -> Source {
        let mut s = Source::new(title);
        s.author = author.map(str::to_owned);
        s.published_at = year.map(|y| Utc.with_ymd_and_hms(y, 6, 1, 0, 0, 0).unwrap());
        s
    }

    #[test]
    fn key_uses_author_then_title_plus_year() {
        let mut t = CitationTracker::new();
        assert_eq!(
            t.add_source(&src("Rust Book", Some("Steve Klabnik"), Some(2023))),
            "steve_2023"
        );
        assert_eq!(t.add_source(&src("Rust Book", None, None)), "rust");
        assert_eq!(
            t.add_source(&src("Ünico Título", None, Some(1999))),
            "ünico_1999",
            "minúscula Unicode"
        );
    }

    #[test]
    fn collisions_get_numeric_suffix_and_same_id_is_idempotent() {
        let mut t = CitationTracker::new();
        let a = src("Alpha", Some("Ada"), Some(2020));
        let b = src("Beta", Some("Ada"), Some(2020));
        let c = src("Gamma", Some("Ada"), Some(2020));
        assert_eq!(t.add_source(&a), "ada_2020");
        assert_eq!(t.add_source(&b), "ada_2020_2");
        assert_eq!(t.add_source(&c), "ada_2020_3");
        assert_eq!(t.add_source(&a), "ada_2020", "mesmo id → mesma chave");
        assert_eq!(t.list_sources().count(), 3);
        assert_eq!(t.get_citation("ada_2020_2").unwrap().title, "Beta");
    }

    #[test]
    fn whitespace_only_author_or_title_does_not_crash_re12() {
        let mut t = CitationTracker::new();
        assert_eq!(
            t.add_source(&src("Título", Some("   "), None)),
            "título",
            "autor em branco → título"
        );
        let blank = src("  ", Some(" "), None);
        assert_eq!(
            t.add_source(&blank),
            blank.id.to_string()[..8],
            "sem nada → prefixo do id"
        );
    }

    #[test]
    fn bibliography_keeps_insertion_order_and_formats_like_python() {
        let mut t = CitationTracker::new();
        let mut a = src("Rust Book", Some("Klabnik"), Some(2023));
        a.url = Some("https://doc.rust-lang.org/book/".into());
        t.add_source(&a);
        t.add_source(&src("Sem Autor", None, None));

        assert_eq!(
            t.format_bibliography(CitationStyle::Apa),
            "## References\n\n1. Klabnik (2023). *Rust Book*. Retrieved from https://doc.rust-lang.org/book/\n\
             2. Unknown (n.d.). *Sem Autor*."
        );
        assert_eq!(
            t.format_bibliography(CitationStyle::parse("mla")),
            "## References\n\n1. Rust Book <https://doc.rust-lang.org/book/>\n2. Sem Autor"
        );
        assert_eq!(CitationStyle::parse("apa"), CitationStyle::Apa);
    }

    #[test]
    fn empty_bibliography_is_just_the_header() {
        assert_eq!(
            CitationTracker::new().format_bibliography(CitationStyle::Apa),
            "## References\n"
        );
    }
}
