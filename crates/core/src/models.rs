//! Modelos de domínio (handoff 02 §2). `id` = UUID v4; datas = UTC.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// Etiqueta. A identidade é o `name` (D-core-5); cor/descrição só existem no banco.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tag {
    /// Nome (chave).
    pub name: String,
    /// Cor opcional.
    #[serde(default)]
    pub color: Option<String>,
    /// Descrição opcional.
    #[serde(default)]
    pub description: Option<String>,
}

impl Tag {
    /// Tag só com nome.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            color: None,
            description: None,
        }
    }
}

/// Fonte de informação (página web, documento, nota manual…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// Identificador estável.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// URL de origem.
    #[serde(default)]
    pub url: Option<String>,
    /// Título.
    pub title: String,
    /// Autor.
    #[serde(default)]
    pub author: Option<String>,
    /// Data de publicação (se conhecida).
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    /// Quando foi acessada/coletada.
    #[serde(default = "Utc::now")]
    pub accessed_at: DateTime<Utc>,
    /// `web`, `document`, `manual`…
    #[serde(default = "default_source_type")]
    pub source_type: String,
    /// Conteúdo bruto extraído.
    #[serde(default)]
    pub raw_content: Option<String>,
    /// Saco aberto de metadados.
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

fn default_source_type() -> String {
    "web".to_owned()
}

impl Source {
    /// Fonte mínima, acessada agora.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            url: None,
            title: title.into(),
            author: None,
            published_at: None,
            accessed_at: Utc::now(),
            source_type: default_source_type(),
            raw_content: None,
            metadata: Map::new(),
        }
    }
}

/// Nota de conhecimento (um arquivo `.md` no vault).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeItem {
    /// Identificador (também o nome do arquivo).
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Título.
    pub title: String,
    /// Corpo Markdown.
    pub content: String,
    /// Resumo opcional.
    #[serde(default)]
    pub summary: Option<String>,
    /// Etiquetas.
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Fontes.
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Criação (UTC).
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    /// Última atualização (UTC).
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    /// Chaves extras do frontmatter (não colidem com as reservadas — KB-6).
    #[serde(default)]
    pub frontmatter: Map<String, Value>,
    /// `[[...]]` capturados do corpo, em bruto.
    #[serde(default)]
    pub wikilinks: Vec<String>,
}

impl KnowledgeItem {
    /// Nota nova com id e datas geradas.
    #[must_use]
    pub fn new(title: impl Into<String>, content: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            content: content.into(),
            summary: None,
            tags: Vec::new(),
            sources: Vec::new(),
            created_at: now,
            updated_at: now,
            frontmatter: Map::new(),
            wikilinks: Vec::new(),
        }
    }

    /// Nomes das tags, na ordem.
    pub fn tag_names(&self) -> impl Iterator<Item = &str> {
        self.tags.iter().map(|t| t.name.as_str())
    }
}

/// Estado de uma sessão de pesquisa. Serializa em `snake_case` (`"active"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchSessionStatus {
    /// Em andamento (padrão).
    #[default]
    Active,
    /// Pausada.
    Paused,
    /// Concluída.
    Completed,
    /// Arquivada.
    Archived,
}

impl ResearchSessionStatus {
    /// Valor textual gravado no banco.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Archived => "archived",
        }
    }

    /// Lê o valor textual. Desconhecido → `None` (RE-4: quem lê decide, sem derrubar a lista).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }

    /// `Active` → `"Active"` (equivalente a `str.title()` do relatório).
    #[must_use]
    pub fn title_case(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Archived => "Archived",
        }
    }
}

/// Sessão de pesquisa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchSession {
    /// Identificador.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Título.
    pub title: String,
    /// Descrição.
    #[serde(default)]
    pub description: Option<String>,
    /// Estado.
    #[serde(default)]
    pub status: ResearchSessionStatus,
    /// Etiquetas.
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Itens de conhecimento ligados (nenhum escritor hoje — RE-6).
    #[serde(default)]
    pub knowledge_items: Vec<Uuid>,
    /// Fontes coletadas.
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Notas acumuladas (Markdown).
    #[serde(default)]
    pub notes: String,
    /// Criação.
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    /// Atualização.
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    /// Metadados abertos.
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

impl ResearchSession {
    /// Sessão nova e ativa.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            description: None,
            status: ResearchSessionStatus::Active,
            tags: Vec::new(),
            knowledge_items: Vec::new(),
            sources: Vec::new(),
            notes: String::new(),
            created_at: now,
            updated_at: now,
            metadata: Map::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_serializes_as_python_values() {
        for (status, text) in [
            (ResearchSessionStatus::Active, "active"),
            (ResearchSessionStatus::Paused, "paused"),
            (ResearchSessionStatus::Completed, "completed"),
            (ResearchSessionStatus::Archived, "archived"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(text));
            assert_eq!(ResearchSessionStatus::parse(text), Some(status));
            assert_eq!(status.as_str(), text);
        }
        assert_eq!(ResearchSessionStatus::parse("weird"), None);
        assert_eq!(
            ResearchSessionStatus::default(),
            ResearchSessionStatus::Active
        );
    }

    #[test]
    fn source_defaults_match_python() {
        let s = Source::new("t");
        assert_eq!(s.source_type, "web");
        assert!(s.url.is_none() && s.author.is_none() && s.raw_content.is_none());
        assert!(s.metadata.is_empty());
    }

    #[test]
    fn deserializing_minimal_json_fills_defaults() {
        let item: KnowledgeItem =
            serde_json::from_value(json!({"title": "T", "content": "C"})).unwrap();
        assert_eq!(item.title, "T");
        assert!(item.tags.is_empty() && item.sources.is_empty());
        assert_ne!(item.id, Uuid::nil());

        let session: ResearchSession = serde_json::from_value(json!({"title": "S"})).unwrap();
        assert_eq!(session.status, ResearchSessionStatus::Active);
        assert!(session.notes.is_empty());
    }

    #[test]
    fn json_round_trip_is_lossless() {
        let mut item = KnowledgeItem::new("T", "corpo [[x]]");
        item.tags = vec![
            Tag::new("a"),
            Tag {
                name: "b".into(),
                color: Some("red".into()),
                description: None,
            },
        ];
        item.summary = Some("resumo".into());
        item.sources.push(Source::new("fonte"));
        item.frontmatter
            .insert("extra".into(), json!({"k": [1, 2]}));
        let back: KnowledgeItem =
            serde_json::from_value(serde_json::to_value(&item).unwrap()).unwrap();
        assert_eq!(back, item);
    }

    #[test]
    fn missing_required_field_is_an_error() {
        assert!(serde_json::from_value::<KnowledgeItem>(json!({"title": "T"})).is_err());
    }

    #[test]
    fn tag_names_preserves_order() {
        let mut item = KnowledgeItem::new("T", "C");
        item.tags = vec![Tag::new("b"), Tag::new("a")];
        assert_eq!(item.tag_names().collect::<Vec<_>>(), ["b", "a"]);
    }
}
