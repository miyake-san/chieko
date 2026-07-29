"""High-level KnowledgeVault - main entry point for knowledge management."""

from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from uuid import UUID

from chieko_core.interfaces import KnowledgeBaseInterface
from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.database import KnowledgeDatabase
from chieko_knowledge_base.search import FullTextSearch
from chieko_knowledge_base.storage import MarkdownStorage
from chieko_knowledge_base.tags import TagManager


class KnowledgeVault(KnowledgeBaseInterface):
    """The central knowledge vault combining Markdown storage and SQLite indexing."""

    def __init__(self, vault_path: Path, db_path: Path) -> None:
        self.storage = MarkdownStorage(vault_path)
        self.database = KnowledgeDatabase(db_path)
        self.fts = FullTextSearch(self.database, self.storage)
        self.tag_manager = TagManager(self.database)

    async def initialize(self) -> None:
        """Initialize the vault (create DB schema, directories)."""
        await self.database.initialize()

    async def add_item(self, item: KnowledgeItem) -> KnowledgeItem:
        """Add a knowledge item to the vault."""
        self.storage.save(item)
        await self.database.upsert_item(item)
        return item

    async def get_item(self, item_id: UUID) -> KnowledgeItem | None:
        """Retrieve a knowledge item by ID."""
        return self.storage.load(item_id)

    async def update_item(self, item: KnowledgeItem) -> KnowledgeItem:
        """Update an existing knowledge item."""
        item.updated_at = datetime.now(UTC)
        self.storage.save(item)
        await self.database.upsert_item(item)
        return item

    async def delete_item(self, item_id: UUID) -> bool:
        """Delete a knowledge item from vault and index."""
        file_deleted = self.storage.delete(item_id)
        db_deleted = await self.database.delete_item(item_id)
        return file_deleted or db_deleted

    async def search(self, query: str, limit: int = 10) -> list[KnowledgeItem]:
        """Full-text search across knowledge items."""
        return await self.fts.search(query, limit=limit)

    async def search_by_tags(self, tags: list[str]) -> list[KnowledgeItem]:
        """Search knowledge items by tags."""
        results: list[KnowledgeItem] = []
        seen: set[UUID] = set()
        for tag_name in tags:
            item_ids = await self.database.get_items_by_tag(tag_name)
            for id_str in item_ids:
                uid = UUID(id_str)
                if uid not in seen:
                    seen.add(uid)
                    item = self.storage.load(uid)
                    if item:
                        results.append(item)
        return results

    async def list_items(
        self, offset: int = 0, limit: int = 50
    ) -> list[KnowledgeItem]:
        """List all knowledge items with pagination."""
        item_ids = await self.database.list_item_ids(offset=offset, limit=limit)
        results: list[KnowledgeItem] = []
        for id_str in item_ids:
            item = self.storage.load(UUID(id_str))
            if item:
                results.append(item)
        return results
