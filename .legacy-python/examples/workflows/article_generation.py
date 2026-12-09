"""Example: Article Generation from Knowledge Items."""

from __future__ import annotations

import asyncio
from pathlib import Path


async def generate_article_example(tmp_vault: Path) -> None:
    """Demonstrate article generation from knowledge items."""
    from chieko_core.models import ArticleType, KnowledgeItem, Source, Tag
    from chieko_article_generator.generator import ArticleGenerator

    # Create sample knowledge items
    items = [
        KnowledgeItem(
            title="Vector Databases Explained",
            content=(
                "Vector databases store high-dimensional embeddings for "
                "semantic similarity search. Popular options include "
                "Pinecone, Weaviate, Chroma, and pgvector."
            ),
            summary="Overview of vector database landscape",
            tags=[Tag(name="vector-db"), Tag(name="ai")],
            sources=[
                Source(
                    title="Pinecone Documentation",
                    url="https://docs.pinecone.io",
                )
            ],
        ),
        KnowledgeItem(
            title="RAG Architecture Patterns",
            content=(
                "Retrieval-Augmented Generation (RAG) combines LLMs with "
                "external knowledge retrieval. Key patterns: naive RAG, "
                "advanced RAG, modular RAG, and graph RAG."
            ),
            summary="RAG design patterns for AI applications",
            tags=[Tag(name="rag"), Tag(name="llm"), Tag(name="ai")],
        ),
    ]

    generator = ArticleGenerator()

    # Generate a technical article
    print("✍️  Generating technical article...")
    article = await generator.generate(
        knowledge_items=items,
        article_type=ArticleType.TECHNICAL,
        title="Building Production RAG Systems with Vector Databases",
    )
    print(f"  Title: {article.title}")
    print(f"  Type: {article.article_type.value}")
    print(f"  Outline: {article.outline}")
    print(f"\n  Content preview:\n{article.content[:500]}...")

    # Generate a LinkedIn post
    print("\n📱 Generating LinkedIn post draft...")
    linkedin = await generator.generate(
        knowledge_items=items[:1],
        article_type=ArticleType.LINKEDIN_POST,
    )
    print(f"\n  LinkedIn draft:\n{linkedin.content}")

    # Generate an executive summary
    print("\n📊 Generating executive summary...")
    summary = await generator.generate(
        knowledge_items=items,
        article_type=ArticleType.EXECUTIVE_SUMMARY,
        title="AI Infrastructure Report Q1 2025",
    )
    print(f"\n  Executive Summary:\n{summary.content}")


if __name__ == "__main__":
    import tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        asyncio.run(generate_article_example(Path(tmpdir)))
