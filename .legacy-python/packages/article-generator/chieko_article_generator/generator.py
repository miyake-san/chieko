"""Article generation from knowledge items and research sessions."""

from __future__ import annotations

from chieko_core.models import Article, ArticleType, KnowledgeItem, Source
from chieko_article_generator.templates import TemplateEngine


class ArticleGenerator:
    """Generates Markdown articles from knowledge items.

    Without an LLM backend, this generates structured Markdown scaffolding
    from the provided knowledge items. LLM integration can be added by
    subclassing and overriding `generate`.
    """

    def __init__(self) -> None:
        self.template_engine = TemplateEngine()

    async def generate(
        self,
        knowledge_items: list[KnowledgeItem],
        article_type: ArticleType,
        title: str | None = None,
        additional_context: str | None = None,
    ) -> Article:
        """Generate an article from knowledge items."""
        derived_title = title or self._derive_title(knowledge_items, article_type)
        outline = await self.generate_outline(derived_title, article_type)
        content = self.template_engine.render(
            article_type=article_type,
            title=derived_title,
            outline=outline,
            knowledge_items=knowledge_items,
            additional_context=additional_context,
        )
        all_sources: list[Source] = []
        for item in knowledge_items:
            all_sources.extend(item.sources)

        all_tags = list({t.name: t for item in knowledge_items for t in item.tags}.values())

        return Article(
            title=derived_title,
            content=content,
            article_type=article_type,
            outline=outline,
            sources=all_sources,
            tags=all_tags,
        )

    async def generate_outline(
        self,
        topic: str,
        article_type: ArticleType,
    ) -> list[str]:
        """Generate an outline for an article."""
        outlines: dict[ArticleType, list[str]] = {
            ArticleType.TECHNICAL: [
                "Introduction",
                "Background & Motivation",
                "Architecture Overview",
                "Implementation Details",
                "Usage Examples",
                "Performance Considerations",
                "Conclusion",
                "References",
            ],
            ArticleType.BLOG_POST: [
                "Hook / Opening",
                "Problem Statement",
                "Solution Overview",
                "Deep Dive",
                "Real-World Examples",
                "Key Takeaways",
                "Call to Action",
            ],
            ArticleType.EXECUTIVE_SUMMARY: [
                "Executive Summary",
                "Key Findings",
                "Recommendations",
                "Next Steps",
            ],
            ArticleType.LINKEDIN_POST: [
                "Opening Hook",
                "Key Insight",
                "Supporting Points",
                "Call to Action",
            ],
            ArticleType.RESEARCH_REPORT: [
                "Abstract",
                "Introduction",
                "Research Questions",
                "Methodology",
                "Findings",
                "Discussion",
                "Conclusion",
                "References",
            ],
        }
        return outlines.get(article_type, ["Introduction", "Content", "Conclusion"])

    @staticmethod
    def _derive_title(
        items: list[KnowledgeItem], article_type: ArticleType
    ) -> str:
        if not items:
            return f"Untitled {article_type.value.replace('_', ' ').title()}"
        titles = [item.title for item in items[:3]]
        return " & ".join(titles)
