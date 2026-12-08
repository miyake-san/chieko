"""Unit tests for Markdown storage."""

from __future__ import annotations

from pathlib import Path

import pytest

from chieko_core.models import KnowledgeItem, Source, Tag
from chieko_knowledge_base.storage import MarkdownStorage


class TestMarkdownStorage:
    @pytest.fixture
    def storage(self, tmp_path: Path) -> MarkdownStorage:
        return MarkdownStorage(tmp_path / "vault")

    def test_save_and_load(self, storage: MarkdownStorage) -> None:
        item = KnowledgeItem(
            title="Test Note",
            content="# Test\n\nThis is a test note with [[wikilink]].",
            tags=[Tag(name="test"), Tag(name="example")],
            summary="A test note",
        )
        path = storage.save(item)
        assert path.exists()

        loaded = storage.load(item.id)
        assert loaded is not None
        assert loaded.id == item.id
        assert loaded.title == "Test Note"
        assert "test" in [t.name for t in loaded.tags]
        assert "wikilink" in loaded.wikilinks

    def test_delete(self, storage: MarkdownStorage) -> None:
        item = KnowledgeItem(title="Delete Me", content="content")
        storage.save(item)
        assert storage.load(item.id) is not None

        result = storage.delete(item.id)
        assert result is True
        assert storage.load(item.id) is None

    def test_delete_nonexistent(self, storage: MarkdownStorage) -> None:
        from uuid import uuid4
        result = storage.delete(uuid4())
        assert result is False

    def test_list_all(self, storage: MarkdownStorage) -> None:
        for i in range(3):
            item = KnowledgeItem(title=f"Item {i}", content=f"Content {i}")
            storage.save(item)
        files = storage.list_all()
        assert len(files) == 3

    def test_frontmatter_roundtrip(self, storage: MarkdownStorage) -> None:
        item = KnowledgeItem(
            title="Frontmatter Test",
            content="Body content",
            frontmatter={"custom_field": "custom_value"},
        )
        storage.save(item)
        loaded = storage.load(item.id)
        assert loaded is not None
        assert loaded.frontmatter.get("custom_field") == "custom_value"

    def test_source_roundtrip(self, storage: MarkdownStorage) -> None:
        source = Source(
            title="Example Source",
            url="https://example.com",
        )
        item = KnowledgeItem(
            title="Sourced Note",
            content="Content",
            sources=[source],
        )
        storage.save(item)
        loaded = storage.load(item.id)
        assert loaded is not None
        assert len(loaded.sources) == 1
        assert loaded.sources[0].title == "Example Source"
