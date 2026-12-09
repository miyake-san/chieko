"""Integration tests for the KnowledgeVault."""

from __future__ import annotations

from pathlib import Path

import pytest
import pytest_asyncio

from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.vault import KnowledgeVault


@pytest.fixture
async def vault(tmp_path: Path) -> KnowledgeVault:
    v = KnowledgeVault(
        vault_path=tmp_path / "vault",
        db_path=tmp_path / "chieko.db",
    )
    await v.initialize()
    return v


class TestKnowledgeVaultIntegration:
    async def test_add_and_get_item(self, vault: KnowledgeVault) -> None:
        item = KnowledgeItem(
            title="Integration Test",
            content="This is integration test content.",
            tags=[Tag(name="integration")],
        )
        saved = await vault.add_item(item)
        assert saved.id == item.id

        retrieved = await vault.get_item(item.id)
        assert retrieved is not None
        assert retrieved.title == "Integration Test"

    async def test_search(self, vault: KnowledgeVault) -> None:
        item = KnowledgeItem(
            title="MCP Protocol Notes",
            content="The Model Context Protocol enables AI agents to communicate.",
        )
        await vault.add_item(item)

        results = await vault.search("Protocol")
        assert any(r.title == "MCP Protocol Notes" for r in results)

    async def test_list_items(self, vault: KnowledgeVault) -> None:
        for i in range(5):
            await vault.add_item(
                KnowledgeItem(title=f"Item {i}", content=f"Content {i}")
            )
        items = await vault.list_items(limit=3)
        assert len(items) <= 3

    async def test_delete_item(self, vault: KnowledgeVault) -> None:
        item = KnowledgeItem(title="To Delete", content="Delete me")
        await vault.add_item(item)

        deleted = await vault.delete_item(item.id)
        assert deleted is True

        retrieved = await vault.get_item(item.id)
        assert retrieved is None

    async def test_search_by_tags(self, vault: KnowledgeVault) -> None:
        item1 = KnowledgeItem(
            title="Tagged AI", content="Content", tags=[Tag(name="ai")]
        )
        item2 = KnowledgeItem(
            title="Tagged Python", content="Content", tags=[Tag(name="python")]
        )
        await vault.add_item(item1)
        await vault.add_item(item2)

        ai_items = await vault.search_by_tags(["ai"])
        assert any(i.title == "Tagged AI" for i in ai_items)
        assert not any(i.title == "Tagged Python" for i in ai_items)
