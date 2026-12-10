//! Extrator de entidades baseado em regex (síncrono, `KG-9`).
//!
//! Padrões suportados:
//! - `URL`: `https?://[^\s]+` com trim de pontuação final (`.`, `,`, `;`, `:`, `)`, `!`, `?`, `]`, `}`) — `KG-7`.
//! - `EMAIL`: `\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b` (corrigido `KG-6`: sem `|` literal no TLD).
//! - `ACRONYM`: `\b[A-Z]{2,}\b`.
//! - `VERSION`: `\bv?\d+\.\d+(?:\.\d+)?\b`.
//!
//! Dedup por valor literal preservando a ordem dos padrões (primeiro padrão vence).

use regex::Regex;
use std::collections::HashSet;

use crate::models::Entity;
use crate::models::EntityType;
use crate::models::GraphError;

/// Padrões de regex para cada tipo de entidade.
/// A ordem define a prioridade no dedup (primeiro vence).
pub static PATTERNS: &[(&str, &str)] = &[
    ("URL", r"https?://[^\s]+"),
    (
        "EMAIL",
        r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b",
    ),
    ("ACRONYM", r"\b[A-Z]{2,}\b"),
    ("VERSION", r"\bv?\d+\.\d+(?:\.\d+)?\b"),
];

/// Extrator de entidades baseado em regex.
///
/// Síncrono, sem estado, thread-safe.
#[derive(Debug, Clone)]
pub struct EntityExtractor {
    compiled: Vec<(EntityType, Regex)>,
}

impl Default for EntityExtractor {
    /// Equivale a [`EntityExtractor::new`] (antes, o `derive(Default)` produzia um
    /// extrator **sem padrões**, que nunca extraía nada).
    fn default() -> Self {
        Self::new()
    }
}

impl EntityExtractor {
    /// Cria um novo extrator com os padrões padrão, falhando de forma explícita
    /// se algum padrão de [`PATTERNS`] não compilar.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidPattern`] se alguma regex estática for inválida.
    pub fn try_new() -> Result<Self, GraphError> {
        let compiled = PATTERNS
            .iter()
            .map(|(name, pattern)| {
                Regex::new(pattern)
                    .map(|regex| (EntityType::parse(name), regex))
                    .map_err(|e| GraphError::InvalidPattern(format!("{name}: {e}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { compiled })
    }

    /// Cria um novo extrator com os padrões padrão (infalível, mantém a assinatura original).
    ///
    /// Os padrões são constantes estáticas cobertas por teste (`all_static_patterns_compile`);
    /// caso um deles um dia não compile, ele é **omitido** em vez de causar pânico.
    /// Use [`EntityExtractor::try_new`] para obter o erro explicitamente.
    #[must_use]
    pub fn new() -> Self {
        let compiled = PATTERNS
            .iter()
            .filter_map(|(name, pattern)| {
                Regex::new(pattern)
                    .ok()
                    .map(|regex| (EntityType::parse(name), regex))
            })
            .collect();
        Self { compiled }
    }

    /// Extrai entidades do texto.
    ///
    /// Retorna vetor de `Entity` com `id` gerado (UUID v4), `name` = valor extraído,
    /// `entity_type` do padrão que fez o match. Dedup por valor literal: primeira
    /// ocorrência (prioridade do padrão) vence.
    #[must_use]
    pub fn extract(&self, text: &str) -> Vec<Entity> {
        let mut entities = Vec::new();
        let mut seen = HashSet::new();

        for (entity_type, regex) in &self.compiled {
            for m in regex.find_iter(text) {
                let mut value = m.as_str().to_owned();

                // KG-7: trim de pontuação final para URLs
                if matches!(entity_type, EntityType::Url) {
                    value = trim_trailing_punctuation(&value);
                }

                if seen.insert(value.clone()) {
                    entities.push(Entity::new(value, *entity_type));
                }
            }
        }
        entities
    }
}

/// Remove pontuação final comum de URLs (`.`, `,`, `;`, `:`, `)`, `!`, `?`, `]`, `}`).
/// Remove TODOS os caracteres de pontuação final (comportamento compatível com Python `trim_end_matches`).
/// Se a string tem apenas 1 caractere e é pontuação, retorna a string original.
fn trim_trailing_punctuation(s: &str) -> String {
    // Se a string tem apenas 1 caractere, não remove (evitaria string vazia)
    if s.chars().count() <= 1 {
        return s.to_owned();
    }
    // Remove TODOS os caracteres de pontuação final
    const TRAILING_PUNCT: &[char] = &['.', ',', ';', ':', ')', '!', '?', ']', '}'];
    let trimmed = s.trim_end_matches(TRAILING_PUNCT);
    // Se removeu tudo (ex.: string só de pontuação), retorna original
    if trimmed.is_empty() {
        s.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_static_patterns_compile() {
        let extractor = EntityExtractor::try_new().unwrap();
        assert_eq!(extractor.compiled.len(), PATTERNS.len());
        // `new()` não omite nenhum padrão enquanto `try_new()` for Ok.
        assert_eq!(EntityExtractor::new().compiled.len(), PATTERNS.len());
    }

    #[test]
    fn default_extractor_is_equivalent_to_new() {
        let text = "Visit https://example.com or NASA v1.2.3";
        let from_default: Vec<_> = EntityExtractor::default()
            .extract(text)
            .into_iter()
            .map(|e| (e.name, e.entity_type))
            .collect();
        let from_new: Vec<_> = EntityExtractor::new()
            .extract(text)
            .into_iter()
            .map(|e| (e.name, e.entity_type))
            .collect();
        assert!(!from_default.is_empty(), "default() não pode ser vazio");
        assert_eq!(from_default, from_new);
    }

    #[test]
    fn trim_trailing_punctuation_basic() {
        assert_eq!(
            trim_trailing_punctuation("https://example.com."),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com,"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com;"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com:"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com)"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com!"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com?"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com]"),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com}"),
            "https://example.com"
        );
    }

    #[test]
    fn trim_trailing_punctuation_multiple_removed() {
        // Remove TODOS os caracteres de pontuação final (como Python trim_end_matches)
        assert_eq!(
            trim_trailing_punctuation("https://example.com.."),
            "https://example.com"
        );
        assert_eq!(
            trim_trailing_punctuation("https://example.com.,,;"),
            "https://example.com"
        );
    }

    #[test]
    fn trim_trailing_punctuation_empty_result() {
        // Se string só tem pontuação, retorna original
        assert_eq!(trim_trailing_punctuation("."), ".");
        assert_eq!(trim_trailing_punctuation("?!"), "?!");
    }

    #[test]
    fn trim_trailing_punctuation_no_change() {
        assert_eq!(
            trim_trailing_punctuation("https://example.com"),
            "https://example.com"
        );
        assert_eq!(trim_trailing_punctuation("hello"), "hello");
    }
}
