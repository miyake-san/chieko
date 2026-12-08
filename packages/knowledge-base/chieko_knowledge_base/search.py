"""Full-text search implementation for the knowledge base."""

from __future__ import annotations

from uuid import UUID

from chieko_core.interfaces import KnowledgeBaseInterface
from chieko_core.models import KnowledgeItem
from chieko_knowledge_base.database import KnowledgeDatabase
from chieko_knowledge_base.storage import MarkdownStorage


class FullTextSearch:
    """FTS5-powered full-text search over knowledge items."""

    def __init__(
        self, database: KnowledgeDatabase, storage: MarkdownStorage
    ) -> None:
        self.database = database
        self.storage = storage

    async def search(self, query: str, limit: int = 10) -> list[KnowledgeItem]:
        """Search knowledge items using full-text search."""
        item_ids = await self.database.full_text_search(query, limit=limit)
        results: list[KnowledgeItem] = []
        for id_str in item_ids:
            item = self.storage.load(UUID(id_str))
            if item:
                results.append(item)
        return results
