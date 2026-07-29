"""Tests for article generation."""

from __future__ import annotations

import pytest

from chieko_core.models import ArticleType, KnowledgeItem, Tag
from chieko_article_generator.generator import ArticleGenerator


class TestArticleGenerator:
    @pytest.fixture
    def generator(self) -> ArticleGenerator:
        return ArticleGenerator()

    @pytest.fixture
    def sample_items(self) -> list[KnowledgeItem]:
        return [
            KnowledgeItem(
                title="MCP Overview",
                content="The Model Context Protocol (MCP) is a standard for AI-agent communication.",
                summary="MCP overview",
                tags=[Tag(name="mcp"), Tag(name="ai")],
            ),
            KnowledgeItem(
                title="Knowledge Graphs",
                content="Knowledge graphs represent entities and their relationships.",
                summary="KG intro",
                tags=[Tag(name="kg")],
            ),
        ]

    async def test_generate_technical_article(
        self, generator: ArticleGenerator, sample_items: list[KnowledgeItem]
    ) -> None:
        article = await generator.generate(
            knowledge_items=sample_items,
            article_type=ArticleType.TECHNICAL,
            title="Building an AI Research Platform",
        )
        assert article.title == "Building an AI Research Platform"
        assert article.article_type == ArticleType.TECHNICAL
        assert len(article.outline) > 0
        assert "Introduction" in article.content

    async def test_generate_blog_post(
        self, generator: ArticleGenerator, sample_items: list[KnowledgeItem]
    ) -> None:
        article = await generator.generate(
            knowledge_items=sample_items,
            article_type=ArticleType.BLOG_POST,
        )
        assert article.article_type == ArticleType.BLOG_POST
        assert article.title is not None

    async def test_generate_outline(
        self, generator: ArticleGenerator
    ) -> None:
        outline = await generator.generate_outline(
            topic="AI Research Tools",
            article_type=ArticleType.TECHNICAL,
        )
        assert len(outline) > 0
        assert "Introduction" in outline

    async def test_generate_executive_summary(
        self, generator: ArticleGenerator, sample_items: list[KnowledgeItem]
    ) -> None:
        article = await generator.generate(
            knowledge_items=sample_items,
            article_type=ArticleType.EXECUTIVE_SUMMARY,
        )
        assert "Executive Summary" in article.content

    async def test_article_collects_sources(
        self, generator: ArticleGenerator, sample_items: list[KnowledgeItem]
    ) -> None:
        from chieko_core.models import Source
        sample_items[0].sources.append(
            Source(title="MCP Spec", url="https://spec.modelcontextprotocol.io")
        )
        article = await generator.generate(
            knowledge_items=sample_items,
            article_type=ArticleType.TECHNICAL,
        )
        assert len(article.sources) >= 1
