"""Unit tests for chieko-core models."""

from __future__ import annotations

from uuid import UUID

import pytest

from chieko_core.models import (
    Article,
    ArticleType,
    Entity,
    KnowledgeItem,
    Relationship,
    ResearchSession,
    ResearchSessionStatus,
    Source,
    Tag,
)


class TestTag:
    def test_create_tag(self) -> None:
        tag = Tag(name="ai", color="#ff0000", description="AI-related notes")
        assert tag.name == "ai"
        assert tag.color == "#ff0000"
        assert tag.description == "AI-related notes"

    def test_create_minimal_tag(self) -> None:
        tag = Tag(name="python")
        assert tag.name == "python"
        assert tag.color is None


class TestSource:
    def test_create_source(self) -> None:
        source = Source(title="Test Source", url="https://example.com")
        assert source.title == "Test Source"
        assert source.url == "https://example.com"
        assert isinstance(source.id, UUID)

    def test_source_defaults(self) -> None:
        source = Source(title="Minimal Source")
        assert source.url is None
        assert source.source_type == "web"
        assert source.metadata == {}


class TestKnowledgeItem:
    def test_create_item(self) -> None:
        item = KnowledgeItem(
            title="Test Item",
            content="# Test\n\nThis is test content.",
            tags=[Tag(name="test")],
        )
        assert item.title == "Test Item"
        assert item.tags[0].name == "test"
        assert isinstance(item.id, UUID)

    def test_item_defaults(self) -> None:
        item = KnowledgeItem(title="Empty", content="")
        assert item.summary is None
        assert item.sources == []
        assert item.wikilinks == []
        assert item.embedding is None
        assert item.frontmatter == {}


class TestResearchSession:
    def test_create_session(self) -> None:
        session = ResearchSession(title="AI Research")
        assert session.title == "AI Research"
        assert session.status == ResearchSessionStatus.ACTIVE
        assert session.notes == ""
        assert session.sources == []

    def test_session_status_enum(self) -> None:
        assert ResearchSessionStatus.ACTIVE.value == "active"
        assert ResearchSessionStatus.COMPLETED.value == "completed"


class TestArticle:
    def test_create_article(self) -> None:
        article = Article(
            title="Test Article",
            content="# Test\n\nContent here.",
            article_type=ArticleType.TECHNICAL,
        )
        assert article.title == "Test Article"
        assert article.article_type == ArticleType.TECHNICAL

    def test_article_types(self) -> None:
        assert ArticleType.BLOG_POST.value == "blog_post"
        assert ArticleType.EXECUTIVE_SUMMARY.value == "executive_summary"
        assert ArticleType.LINKEDIN_POST.value == "linkedin_post"


class TestEntityRelationship:
    def test_create_entity(self) -> None:
        entity = Entity(name="Python", entity_type="TECHNOLOGY")
        assert entity.name == "Python"
        assert entity.entity_type == "TECHNOLOGY"
        assert isinstance(entity.id, UUID)

    def test_create_relationship(self) -> None:
        e1 = Entity(name="Python", entity_type="LANGUAGE")
        e2 = Entity(name="FastAPI", entity_type="FRAMEWORK")
        rel = Relationship(
            source_entity_id=e1.id,
            target_entity_id=e2.id,
            relationship_type="USED_BY",
        )
        assert rel.source_entity_id == e1.id
        assert rel.target_entity_id == e2.id
        assert rel.relationship_type == "USED_BY"
        assert rel.weight == 1.0
