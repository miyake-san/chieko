//! Modelos tipados para o grafo de conhecimento.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Tipo de entidade no grafo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum EntityType {
    /// Conceito genérico.
    #[default]
    Concept,
    /// Pessoa.
    Person,
    /// Organização.
    Organization,
    /// Local.
    Location,
    /// Evento.
    Event,
    /// Documento.
    Document,
    /// URL.
    Url,
    /// E-mail.
    Email,
    /// Sigla/acrônimo.
    Acronym,
    /// Versão (ex.: 1.2.3, v2.0).
    Version,
    /// Outro tipo não categorizado.
    Other,
}

impl EntityType {
    /// Retorna a representação textual (snake_case).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Concept => "concept",
            Self::Person => "person",
            Self::Organization => "organization",
            Self::Location => "location",
            Self::Event => "event",
            Self::Document => "document",
            Self::Url => "url",
            Self::Email => "email",
            Self::Acronym => "acronym",
            Self::Version => "version",
            Self::Other => "other",
        }
    }

    /// Converte de string (case-insensitive).
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "concept" => Self::Concept,
            "person" => Self::Person,
            "organization" => Self::Organization,
            "location" => Self::Location,
            "event" => Self::Event,
            "document" => Self::Document,
            "url" => Self::Url,
            "email" => Self::Email,
            "acronym" => Self::Acronym,
            "version" => Self::Version,
            _ => Self::Other,
        }
    }
}

/// Entidade no grafo de conhecimento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    /// Identificador único (UUID v4).
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Nome da entidade (exibição).
    pub name: String,
    /// Tipo da entidade.
    #[serde(default)]
    pub entity_type: EntityType,
    /// Descrição opcional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Propriedades livres (JSON).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub properties: HashMap<String, serde_json::Value>,
}

impl Entity {
    /// Cria uma nova entidade com ID gerado.
    #[must_use]
    pub fn new(name: impl Into<String>, entity_type: EntityType) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            entity_type,
            description: None,
            properties: HashMap::new(),
        }
    }

    /// Cria uma nova entidade com ID específico.
    #[must_use]
    pub fn with_id(id: Uuid, name: impl Into<String>, entity_type: EntityType) -> Self {
        Self {
            id,
            name: name.into(),
            entity_type,
            description: None,
            properties: HashMap::new(),
        }
    }
}

/// Relacionamento (aresta) entre duas entidades.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    /// Identificador único da aresta.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// ID da entidade origem.
    pub source_id: Uuid,
    /// ID da entidade destino.
    pub target_id: Uuid,
    /// Tipo do relacionamento (ex.: "relates_to", "part_of", "mentions").
    pub relationship_type: String,
    /// Peso da aresta (default 1.0).
    #[serde(default = "default_weight")]
    pub weight: f64,
    /// Propriedades livres (JSON).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub properties: HashMap<String, serde_json::Value>,
    /// Evidência textual opcional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

fn default_weight() -> f64 {
    1.0
}

impl Relationship {
    /// Cria um novo relacionamento com ID gerado.
    #[must_use]
    pub fn new(source_id: Uuid, target_id: Uuid, relationship_type: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            source_id,
            target_id,
            relationship_type: relationship_type.into(),
            weight: 1.0,
            properties: HashMap::new(),
            evidence: None,
        }
    }

    /// Cria um novo relacionamento com ID específico.
    #[must_use]
    pub fn with_id(
        id: Uuid,
        source_id: Uuid,
        target_id: Uuid,
        relationship_type: impl Into<String>,
    ) -> Self {
        Self {
            id,
            source_id,
            target_id,
            relationship_type: relationship_type.into(),
            weight: 1.0,
            properties: HashMap::new(),
            evidence: None,
        }
    }
}

/// Erros do grafo de conhecimento.
#[derive(Debug, Error)]
pub enum GraphError {
    /// Entidade não encontrada.
    #[error("entidade não encontrada: {0}")]
    EntityNotFound(Uuid),

    /// Relacionamento não encontrado.
    #[error("relacionamento não encontrado: {0}")]
    RelationshipNotFound(Uuid),

    /// Entidade de origem ou destino não existe.
    #[error("entidade referenciada não existe: {0}")]
    ReferencedEntityNotFound(Uuid),

    /// Erro do banco de dados.
    #[error("erro do banco de dados: {0}")]
    Database(#[from] rusqlite::Error),

    /// Erro de serialização JSON.
    #[error("erro de serialização: {0}")]
    Json(#[from] serde_json::Error),

    /// Fator de amortecimento do `PageRank` fora do intervalo aberto `(0.0, 1.0)`
    /// (inclui `NaN` e infinitos).
    #[error("damping inválido: {0} (esperado um valor finito no intervalo aberto (0.0, 1.0))")]
    InvalidDamping(f64),

    /// Padrão de regex do extrator não compila.
    #[error("padrão de regex inválido: {0}")]
    InvalidPattern(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_type_parse_and_as_str() {
        for (typ, s) in [
            (EntityType::Concept, "concept"),
            (EntityType::Person, "person"),
            (EntityType::Organization, "organization"),
            (EntityType::Location, "location"),
            (EntityType::Event, "event"),
            (EntityType::Document, "document"),
            (EntityType::Url, "url"),
            (EntityType::Email, "email"),
            (EntityType::Acronym, "acronym"),
            (EntityType::Version, "version"),
            (EntityType::Other, "other"),
        ] {
            assert_eq!(typ.as_str(), s);
            assert_eq!(EntityType::parse(s), typ);
            assert_eq!(EntityType::parse(&s.to_uppercase()), typ);
        }
        assert_eq!(EntityType::parse("unknown"), EntityType::Other);
    }

    #[test]
    fn entity_creation_and_equality() {
        let e1 = Entity::new("Test", EntityType::Concept);
        let e2 = Entity::with_id(e1.id, "Test", EntityType::Concept);
        assert_eq!(e1, e2);
    }

    #[test]
    fn relationship_creation_and_equality() {
        let src = Uuid::new_v4();
        let dst = Uuid::new_v4();
        let r1 = Relationship::new(src, dst, "relates_to");
        let r2 = Relationship::with_id(r1.id, src, dst, "relates_to");
        assert_eq!(r1, r2);
    }

    #[test]
    fn relationship_default_weight() {
        let r = Relationship::new(Uuid::new_v4(), Uuid::new_v4(), "test");
        assert_eq!(r.weight, 1.0);
    }
}
