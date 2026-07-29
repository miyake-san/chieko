"""Abstract interfaces for Chieko platform components."""

from __future__ import annotations

from abc import ABC, abstractmethod
from typing import Any
from uuid import UUID

from chieko_core.models import (
    Article,
    ArticleType,
    Entity,
    KnowledgeItem,
    Relationship,
    ResearchSession,
    Source,
    Tag,
)


class KnowledgeBaseInterface(ABC):
    """Abstract interface for knowledge base backends."""

    @abstractmethod
    async def add_item(self, item: KnowledgeItem) -> KnowledgeItem:
        """Add a knowledge item to the store."""
        ...

    @abstractmethod
    async def get_item(self, item_id: UUID) -> KnowledgeItem | None:
        """Retrieve a knowledge item by ID."""
        ...

    @abstractmethod
    async def update_item(self, item: KnowledgeItem) -> KnowledgeItem:
        """Update an existing knowledge item."""
        ...

    @abstractmethod
    async def delete_item(self, item_id: UUID) -> bool:
        """Delete a knowledge item by ID."""
        ...

    @abstractmethod
    async def search(self, query: str, limit: int = 10) -> list[KnowledgeItem]:
        """Full-text search across knowledge items."""
        ...

    @abstractmethod
    async def search_by_tags(self, tags: list[str]) -> list[KnowledgeItem]:
        """Search knowledge items by tags."""
        ...

    @abstractmethod
    async def list_items(
        self, offset: int = 0, limit: int = 50
    ) -> list[KnowledgeItem]:
        """List all knowledge items with pagination."""
        ...


class VectorSearchInterface(ABC):
    """Abstract interface for vector search backends."""

    @abstractmethod
    async def index_item(self, item: KnowledgeItem) -> None:
        """Index a knowledge item for vector search."""
        ...

    @abstractmethod
    async def semantic_search(
        self, query: str, limit: int = 10
    ) -> list[tuple[KnowledgeItem, float]]:
        """Perform semantic/vector search, returning items with scores."""
        ...

    @abstractmethod
    async def delete_index(self, item_id: UUID) -> None:
        """Remove an item from the vector index."""
        ...


class KnowledgeGraphInterface(ABC):
    """Abstract interface for knowledge graph backends."""

    @abstractmethod
    async def add_entity(self, entity: Entity) -> Entity:
        """Add an entity to the graph."""
        ...

    @abstractmethod
    async def add_relationship(self, relationship: Relationship) -> Relationship:
        """Add a relationship between entities."""
        ...

    @abstractmethod
    async def get_neighbors(
        self, entity_id: UUID, max_depth: int = 1
    ) -> list[Entity]:
        """Get neighboring entities up to a given depth."""
        ...

    @abstractmethod
    async def extract_entities(self, text: str) -> list[Entity]:
        """Extract entities from text."""
        ...

    @abstractmethod
    async def find_path(
        self, source_id: UUID, target_id: UUID
    ) -> list[Entity]:
        """Find a path between two entities in the graph."""
        ...


class ResearchEngineInterface(ABC):
    """Abstract interface for research engine backends."""

    @abstractmethod
    async def create_session(
        self, title: str, description: str | None = None
    ) -> ResearchSession:
        """Create a new research session."""
        ...

    @abstractmethod
    async def get_session(self, session_id: UUID) -> ResearchSession | None:
        """Retrieve a research session."""
        ...

    @abstractmethod
    async def add_source(
        self, session_id: UUID, source: Source
    ) -> ResearchSession:
        """Add a source to a research session."""
        ...

    @abstractmethod
    async def generate_report(self, session_id: UUID) -> str:
        """Generate a research report for a session."""
        ...

    @abstractmethod
    async def list_sessions(self) -> list[ResearchSession]:
        """List all research sessions."""
        ...


class ArticleGeneratorInterface(ABC):
    """Abstract interface for article generation backends."""

    @abstractmethod
    async def generate(
        self,
        knowledge_items: list[KnowledgeItem],
        article_type: ArticleType,
        title: str | None = None,
        additional_context: str | None = None,
    ) -> Article:
        """Generate an article from knowledge items."""
        ...

    @abstractmethod
    async def generate_outline(
        self,
        topic: str,
        article_type: ArticleType,
    ) -> list[str]:
        """Generate an outline for an article."""
        ...


class TagManagerInterface(ABC):
    """Abstract interface for tag management."""

    @abstractmethod
    async def create_tag(self, tag: Tag) -> Tag:
        """Create a new tag."""
        ...

    @abstractmethod
    async def list_tags(self) -> list[Tag]:
        """List all available tags."""
        ...

    @abstractmethod
    async def delete_tag(self, tag_name: str) -> bool:
        """Delete a tag by name."""
        ...

    @abstractmethod
    async def merge_tags(self, source: str, target: str) -> Tag:
        """Merge source tag into target tag."""
        ...
