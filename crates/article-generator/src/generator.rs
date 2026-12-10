//! Lógica de geração de artigos (`ArticleGenerator` e `generate_outline`).

use chieko_core::{KnowledgeItem, Source, Tag};
use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use serde_json::Map;
use uuid::Uuid;

use crate::{
    model::{Article, ArticleType, RenderContext, SourceCtx},
    templates::{render, truncate_chars},
};

const TECHNICAL_OUTLINE: &[&str] = &[
    "Introduction",
    "Background & Motivation",
    "Architecture Overview",
    "Implementation Details",
    "Usage Examples",
    "Performance Considerations",
    "Conclusion",
    "References",
];

const BLOG_POST_OUTLINE: &[&str] = &[
    "Hook / Opening",
    "Problem Statement",
    "Solution Overview",
    "Deep Dive",
    "Real-World Examples",
    "Key Takeaways",
    "Call to Action",
];

const EXECUTIVE_SUMMARY_OUTLINE: &[&str] = &[
    "Executive Summary",
    "Key Findings",
    "Recommendations",
    "Next Steps",
];

const LINKEDIN_POST_OUTLINE: &[&str] = &[
    "Opening Hook",
    "Key Insight",
    "Supporting Points",
    "Call to Action",
];

const RESEARCH_REPORT_OUTLINE: &[&str] = &[
    "Abstract",
    "Introduction",
    "Research Questions",
    "Methodology",
    "Findings",
    "Discussion",
    "Conclusion",
    "References",
];

/// Retorna as seções estáticas de um tipo de artigo (`handoff-06` §2). Função síncrona (`AG-7`).
#[must_use]
pub fn generate_outline(article_type: ArticleType) -> Vec<String> {
    let slice = match article_type {
        ArticleType::Technical => TECHNICAL_OUTLINE,
        ArticleType::BlogPost => BLOG_POST_OUTLINE,
        ArticleType::ExecutiveSummary => EXECUTIVE_SUMMARY_OUTLINE,
        ArticleType::LinkedInPost => LINKEDIN_POST_OUTLINE,
        ArticleType::ResearchReport => RESEARCH_REPORT_OUTLINE,
    };
    slice.iter().map(|s| (*s).to_owned()).collect()
}

/// Gerador determinístico de esqueletos de artigos em Markdown (`AG-7`: síncrono, sem I/O).
#[derive(Debug, Default, Clone, Copy)]
pub struct ArticleGenerator;

impl ArticleGenerator {
    /// Cria uma instância do gerador.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Retorna o esqueleto para `article_type` (o argumento `_topic` existe apenas por
    /// compatibilidade de assinatura com o legado Python — `handoff-06` §2).
    #[must_use]
    pub fn generate_outline(&self, _topic: &str, article_type: ArticleType) -> Vec<String> {
        generate_outline(article_type)
    }

    /// Gera um [`Article`] completo usando o relógio `now` injetado (`AG-4`).
    #[must_use]
    pub fn generate(
        &self,
        knowledge_items: &[KnowledgeItem],
        article_type: ArticleType,
        title: Option<&str>,
        additional_context: Option<&str>,
        now: DateTime<Utc>,
    ) -> Article {
        let derived_title = title.filter(|t| !t.is_empty()).map_or_else(
            || derive_title(knowledge_items, article_type),
            str::to_owned,
        );
        let outline = self.generate_outline(&derived_title, article_type);

        let all_sources: Vec<Source> = knowledge_items
            .iter()
            .flat_map(|item| item.sources.iter().cloned())
            .collect();

        // AG-1: ordem determinística de primeira aparição (`IndexMap`), atualizando o último `Tag`
        // de mesmo `name` igual ao dict comprehension `{t.name: t ...}` do Python >= 3.7.
        let mut tag_map: IndexMap<&str, Tag> = IndexMap::new();
        for item in knowledge_items {
            for tag in &item.tags {
                tag_map.insert(tag.name.as_str(), tag.clone());
            }
        }
        let all_tags: Vec<Tag> = tag_map.into_values().collect();
        let tags_joined = all_tags
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");

        let intro_content = additional_context
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback_intro(knowledge_items));

        let ctx = RenderContext {
            article_type,
            title: &derived_title,
            outline: &outline,
            knowledge_items,
            sources: all_sources.iter().map(SourceCtx::from).collect(),
            tags_joined,
            intro_content,
            now_date: now.format("%Y-%m-%d").to_string(),
        };
        let content = render(&ctx);

        Article {
            id: Uuid::new_v4(),
            title: derived_title,
            content,
            article_type,
            outline,
            sources: all_sources,
            tags: all_tags,
            session_id: None,
            created_at: now,
            metadata: Map::new(),
        }
    }
}

fn derive_title(items: &[KnowledgeItem], article_type: ArticleType) -> String {
    if items.is_empty() {
        return format!("Untitled {}", article_type.untitled_label());
    }
    items
        .iter()
        .take(3)
        .map(|item| item.title.as_str())
        .collect::<Vec<_>>()
        .join(" & ")
}

fn fallback_intro(items: &[KnowledgeItem]) -> &str {
    let Some(first) = items.first() else {
        return "";
    };
    first
        .summary
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| truncate_chars(&first.content, 200))
}
