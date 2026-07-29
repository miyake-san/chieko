"""Unit tests for tag management."""

from __future__ import annotations

from pathlib import Path

import pytest

from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.database import KnowledgeDatabase
from chieko_knowledge_base.tags import TagManager


class TestTagManager:
    @pytest.fixture
    async def database(self, tmp_path: Path) -> KnowledgeDatabase:
        db = KnowledgeDatabase(tmp_path / "chieko.db")
        await db.initialize()
        return db

    @pytest.fixture
    def tag_manager(self, database: KnowledgeDatabase) -> TagManager:
        return TagManager(database)

    async def test_create_and_list_tags(self, tag_manager: TagManager) -> None:
        await tag_manager.create_tag(Tag(name="ai", color="#ff0000"))
        tags = await tag_manager.list_tags()
        assert any(t.name == "ai" and t.color == "#ff0000" for t in tags)

    async def test_delete_tag(self, tag_manager: TagManager) -> None:
        await tag_manager.create_tag(Tag(name="temp"))
        assert await tag_manager.delete_tag("temp") is True
        tags = await tag_manager.list_tags()
        assert not any(t.name == "temp" for t in tags)

    async def test_merge_tags_retags_items_and_removes_source(
        self, tag_manager: TagManager, database: KnowledgeDatabase
    ) -> None:
        item = KnowledgeItem(
            title="Merge Test", content="content", tags=[Tag(name="python")]
        )
        await database.upsert_item(item)
        await tag_manager.create_tag(Tag(name="python"))
        await tag_manager.create_tag(Tag(name="programming"))

        merged = await tag_manager.merge_tags("python", "programming")

        assert merged.name == "programming"
        item_ids = await database.get_items_by_tag("programming")
        assert str(item.id) in item_ids
        tags = await tag_manager.list_tags()
        assert not any(t.name == "python" for t in tags)

    async def test_merge_tags_target_without_existing_row(
        self, tag_manager: TagManager, database: KnowledgeDatabase
    ) -> None:
        item = KnowledgeItem(
            title="Merge Test", content="content", tags=[Tag(name="src")]
        )
        await database.upsert_item(item)
        await tag_manager.create_tag(Tag(name="src"))

        merged = await tag_manager.merge_tags("src", "dest")

        assert merged.name == "dest"
        item_ids = await database.get_items_by_tag("dest")
        assert str(item.id) in item_ids

    async def test_merge_tags_does_not_duplicate_existing_association(
        self, tag_manager: TagManager, database: KnowledgeDatabase
    ) -> None:
        item = KnowledgeItem(
            title="Merge Test",
            content="content",
            tags=[Tag(name="src"), Tag(name="dest")],
        )
        await database.upsert_item(item)
        await tag_manager.create_tag(Tag(name="src"))
        await tag_manager.create_tag(Tag(name="dest"))

        await tag_manager.merge_tags("src", "dest")

        item_ids = await database.get_items_by_tag("dest")
        assert item_ids.count(str(item.id)) == 1
