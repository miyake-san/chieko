"""Integration tests for the Research Session Manager."""

from __future__ import annotations

from pathlib import Path

import pytest

from chieko_core.models import ResearchSessionStatus, Source
from chieko_research_engine.session import ResearchSessionManager


@pytest.fixture
async def manager(tmp_path: Path) -> ResearchSessionManager:
    m = ResearchSessionManager(tmp_path / "chieko.db")
    await m.initialize()
    return m


class TestResearchSessionIntegration:
    async def test_create_and_get_session(
        self, manager: ResearchSessionManager
    ) -> None:
        session = await manager.create_session(
            title="AI Research", description="Researching AI trends"
        )
        assert session.title == "AI Research"
        assert session.status == ResearchSessionStatus.ACTIVE

        retrieved = await manager.get_session(session.id)
        assert retrieved is not None
        assert retrieved.title == "AI Research"
        assert retrieved.description == "Researching AI trends"

    async def test_add_note(self, manager: ResearchSessionManager) -> None:
        session = await manager.create_session(title="Note Test")
        updated = await manager.add_note(session.id, "This is a test note.")
        assert "This is a test note." in updated.notes

    async def test_add_source(self, manager: ResearchSessionManager) -> None:
        session = await manager.create_session(title="Source Test")
        source = Source(title="Example Docs", url="https://example.com")
        updated = await manager.add_source(session.id, source)
        assert len(updated.sources) == 1
        assert updated.sources[0].title == "Example Docs"

    async def test_complete_session(
        self, manager: ResearchSessionManager
    ) -> None:
        session = await manager.create_session(title="Complete Me")
        completed = await manager.complete_session(session.id)
        assert completed.status == ResearchSessionStatus.COMPLETED

    async def test_list_sessions(self, manager: ResearchSessionManager) -> None:
        for i in range(3):
            await manager.create_session(title=f"Session {i}")
        sessions = await manager.list_sessions()
        assert len(sessions) >= 3

    async def test_delete_session(self, manager: ResearchSessionManager) -> None:
        session = await manager.create_session(title="Delete Me")
        deleted = await manager.delete_session(session.id)
        assert deleted is True

        retrieved = await manager.get_session(session.id)
        assert retrieved is None
