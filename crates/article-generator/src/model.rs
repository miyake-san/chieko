//! Modelos de artigo e contexto pré-computado de template (`handoff-06`).

use std::{fmt, str::FromStr};

use chieko_core::{KnowledgeItem, Source, Tag};
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// Tipo de artigo gerado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArticleType {
    /// Artigo técnico aprofundado com notas por fonte e referências em Markdown.
    Technical,
    /// Post de blog estruturado.
    BlogPost,
    /// Sumário executivo com achados, recomendações e próximos passos.
    ExecutiveSummary,
    /// Rascunho curto para LinkedIn com destaques.
    #[serde(rename = "linkedin_post")]
    LinkedInPost,
    /// Relatório formal com resumo executivo (`Abstract`), seções e referências citadas.
    ResearchReport,
}

impl ArticleType {
    /// Todos os tipos suportados, em ordem estável.
    pub const ALL: [Self; 5] = [
        Self::Technical,
        Self::BlogPost,
        Self::ExecutiveSummary,
        Self::LinkedInPost,
        Self::ResearchReport,
    ];

    /// Valor serializado no frontmatter e no JSON (igual ao `ArticleType.value` do Python).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Technical => "technical",
            Self::BlogPost => "blog_post",
            Self::ExecutiveSummary => "executive_summary",
            Self::LinkedInPost => "linkedin_post",
            Self::ResearchReport => "research_report",
        }
    }

    /// Sufixo usado quando não há itens para derivar título (`Untitled <Label>`).
    /// Mantém `"Linkedin Post"` para paridade com `value.replace("_", " ").title()` do Python.
    #[must_use]
    pub(crate) const fn untitled_label(self) -> &'static str {
        match self {
            Self::Technical => "Technical",
            Self::BlogPost => "Blog Post",
            Self::ExecutiveSummary => "Executive Summary",
            Self::LinkedInPost => "Linkedin Post",
            Self::ResearchReport => "Research Report",
        }
    }
}

impl fmt::Display for ArticleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ArticleType {
    type Err = ArticleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "technical" => Ok(Self::Technical),
            "blog_post" => Ok(Self::BlogPost),
            "executive_summary" => Ok(Self::ExecutiveSummary),
            "linkedin_post" => Ok(Self::LinkedInPost),
            "research_report" => Ok(Self::ResearchReport),
            other => Err(ArticleError::InvalidArticleType(other.to_owned())),
        }
    }
}

/// Erro tipado do gerador de artigos.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArticleError {
    /// Nome de tipo de artigo desconhecido.
    #[error("unknown article type: {0}")]
    InvalidArticleType(String),
}

/// Artigo gerado a partir de notas de conhecimento (`KnowledgeItem`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Article {
    /// Identificador único.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Título derivado ou informado.
    pub title: String,
    /// Corpo completo em Markdown (incluindo frontmatter YAML).
    pub content: String,
    /// Tipo do artigo.
    pub article_type: ArticleType,
    /// Lista de seções do esqueleto.
    #[serde(default)]
    pub outline: Vec<String>,
    /// Fontes concatenadas dos itens (na ordem de entrada).
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Etiquetas deduplicadas por `name` em ordem determinística (`AG-1`).
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Sessão de pesquisa associada, quando aplicável.
    #[serde(default)]
    pub session_id: Option<Uuid>,
    /// Data/hora de criação (injetada na geração — `AG-4`).
    pub created_at: DateTime<Utc>,
    /// Metadados extensíveis.
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

/// Contexto pré-computado para renderização (`AG-5`: evita acesso a `.year` em template).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceCtx<'a> {
    pub(crate) title: &'a str,
    pub(crate) url: Option<&'a str>,
    pub(crate) author: Option<&'a str>,
    pub(crate) year: Option<i32>,
}

impl<'a> From<&'a Source> for SourceCtx<'a> {
    fn from(src: &'a Source) -> Self {
        Self {
            title: &src.title,
            url: src.url.as_deref().filter(|u| !u.is_empty()),
            author: src.author.as_deref().filter(|a| !a.is_empty()),
            year: src.published_at.map(|dt| dt.year()),
        }
    }
}

/// Dados preparados para renderização dos templates.
#[derive(Debug)]
pub(crate) struct RenderContext<'a> {
    pub(crate) article_type: ArticleType,
    pub(crate) title: &'a str,
    pub(crate) outline: &'a [String],
    pub(crate) knowledge_items: &'a [KnowledgeItem],
    pub(crate) sources: Vec<SourceCtx<'a>>,
    pub(crate) tags_joined: String,
    pub(crate) intro_content: &'a str,
    pub(crate) now_date: String,
}
