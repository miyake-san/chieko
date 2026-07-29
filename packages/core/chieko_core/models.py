"""Core Pydantic models for the Chieko platform."""

from __future__ import annotations

from datetime import UTC, datetime
from enum import Enum
from typing import Any
from uuid import UUID, uuid4

from pydantic import BaseModel, Field


class Tag(BaseModel):
    """A tag for categorizing knowledge items."""

    name: str
    color: str | None = None
    description: str | None = None


class Source(BaseModel):
    """A tracked source for knowledge items and citations."""

    id: UUID = Field(default_factory=uuid4)
    url: str | None = None
    title: str
    author: str | None = None
    published_at: datetime | None = None
    accessed_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    source_type: str = "web"
    raw_content: str | None = None
    metadata: dict[str, Any] = Field(default_factory=dict)


class KnowledgeItem(BaseModel):
    """A single unit of knowledge stored in the vault."""

    id: UUID = Field(default_factory=uuid4)
    title: str
    content: str
    summary: str | None = None
    tags: list[Tag] = Field(default_factory=list)
    sources: list[Source] = Field(default_factory=list)
    created_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    updated_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    frontmatter: dict[str, Any] = Field(default_factory=dict)
    wikilinks: list[str] = Field(default_factory=list)
    embedding: list[float] | None = None


class ResearchSessionStatus(str, Enum):
    """Status of a research session."""

    ACTIVE = "active"
    PAUSED = "paused"
    COMPLETED = "completed"
    ARCHIVED = "archived"


class ResearchSession(BaseModel):
    """A research session that groups related research activities."""

    id: UUID = Field(default_factory=uuid4)
    title: str
    description: str | None = None
    status: ResearchSessionStatus = ResearchSessionStatus.ACTIVE
    tags: list[Tag] = Field(default_factory=list)
    knowledge_items: list[UUID] = Field(default_factory=list)
    sources: list[Source] = Field(default_factory=list)
    notes: str = ""
    created_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    updated_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    metadata: dict[str, Any] = Field(default_factory=dict)


class ArticleType(str, Enum):
    """Type of generated article."""

    TECHNICAL = "technical"
    BLOG_POST = "blog_post"
    EXECUTIVE_SUMMARY = "executive_summary"
    LINKEDIN_POST = "linkedin_post"
    RESEARCH_REPORT = "research_report"


class Article(BaseModel):
    """A generated article from research notes."""

    id: UUID = Field(default_factory=uuid4)
    title: str
    content: str
    article_type: ArticleType
    outline: list[str] = Field(default_factory=list)
    sources: list[Source] = Field(default_factory=list)
    tags: list[Tag] = Field(default_factory=list)
    session_id: UUID | None = None
    created_at: datetime = Field(default_factory=lambda: datetime.now(UTC))
    metadata: dict[str, Any] = Field(default_factory=dict)


class Entity(BaseModel):
    """An entity extracted from knowledge items for the knowledge graph."""

    id: UUID = Field(default_factory=uuid4)
    name: str
    entity_type: str
    description: str | None = None
    properties: dict[str, Any] = Field(default_factory=dict)
    source_ids: list[UUID] = Field(default_factory=list)


class Relationship(BaseModel):
    """A relationship between two entities in the knowledge graph."""

    id: UUID = Field(default_factory=uuid4)
    source_entity_id: UUID
    target_entity_id: UUID
    relationship_type: str
    weight: float = 1.0
    properties: dict[str, Any] = Field(default_factory=dict)
    evidence: str | None = None
