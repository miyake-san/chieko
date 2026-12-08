"""Research session management."""

from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path
from uuid import UUID

import aiosqlite

from chieko_core.models import ResearchSession, ResearchSessionStatus, Source, Tag


class ResearchSessionManager:
    """Manages research sessions with persistent SQLite storage."""

    def __init__(self, db_path: Path) -> None:
        self.db_path = db_path
        self.db_path.parent.mkdir(parents=True, exist_ok=True)

    async def initialize(self) -> None:
        """Create the sessions table if it doesn't exist."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute("""
                CREATE TABLE IF NOT EXISTS research_sessions (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    description TEXT,
                    status TEXT NOT NULL DEFAULT 'active',
                    notes TEXT NOT NULL DEFAULT '',
                    tags_json TEXT NOT NULL DEFAULT '[]',
                    sources_json TEXT NOT NULL DEFAULT '[]',
                    knowledge_item_ids_json TEXT NOT NULL DEFAULT '[]',
                    metadata_json TEXT NOT NULL DEFAULT '{}',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                )
            """)
            await db.commit()

    async def create_session(
        self,
        title: str,
        description: str | None = None,
        tags: list[Tag] | None = None,
    ) -> ResearchSession:
        """Create and persist a new research session."""
        session = ResearchSession(
            title=title,
            description=description,
            tags=tags or [],
        )
        await self._save(session)
        return session

    async def get_session(self, session_id: UUID) -> ResearchSession | None:
        """Retrieve a session by ID."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            async with db.execute(
                "SELECT * FROM research_sessions WHERE id = ?", (str(session_id),)
            ) as cursor:
                row = await cursor.fetchone()
                if not row:
                    return None
                return self._row_to_session(dict(row))

    async def update_session(self, session: ResearchSession) -> ResearchSession:
        """Update an existing session."""
        session.updated_at = datetime.now(UTC)
        await self._save(session)
        return session

    async def add_source(
        self, session_id: UUID, source: Source
    ) -> ResearchSession:
        """Add a source to a session."""
        session = await self.get_session(session_id)
        if not session:
            raise ValueError(f"Session {session_id} not found")
        session.sources.append(source)
        return await self.update_session(session)

    async def add_note(self, session_id: UUID, note: str) -> ResearchSession:
        """Append a note to a research session."""
        session = await self.get_session(session_id)
        if not session:
            raise ValueError(f"Session {session_id} not found")
        timestamp = datetime.now(UTC).isoformat()
        session.notes += f"\n\n## {timestamp}\n{note}"
        return await self.update_session(session)

    async def complete_session(self, session_id: UUID) -> ResearchSession:
        """Mark a session as completed."""
        session = await self.get_session(session_id)
        if not session:
            raise ValueError(f"Session {session_id} not found")
        session.status = ResearchSessionStatus.COMPLETED
        return await self.update_session(session)

    async def list_sessions(
        self, status: ResearchSessionStatus | None = None
    ) -> list[ResearchSession]:
        """List sessions, optionally filtered by status."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            if status:
                query = "SELECT * FROM research_sessions WHERE status = ? ORDER BY updated_at DESC"
                params: tuple = (status.value,)
            else:
                query = "SELECT * FROM research_sessions ORDER BY updated_at DESC"
                params = ()
            async with db.execute(query, params) as cursor:
                rows = await cursor.fetchall()
                return [self._row_to_session(dict(row)) for row in rows]

    async def delete_session(self, session_id: UUID) -> bool:
        """Delete a research session."""
        async with aiosqlite.connect(self.db_path) as db:
            cursor = await db.execute(
                "DELETE FROM research_sessions WHERE id = ?", (str(session_id),)
            )
            await db.commit()
            return (cursor.rowcount or 0) > 0

    async def _save(self, session: ResearchSession) -> None:
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                """
                INSERT INTO research_sessions
                    (id, title, description, status, notes, tags_json, sources_json,
                     knowledge_item_ids_json, metadata_json, created_at, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    description = excluded.description,
                    status = excluded.status,
                    notes = excluded.notes,
                    tags_json = excluded.tags_json,
                    sources_json = excluded.sources_json,
                    knowledge_item_ids_json = excluded.knowledge_item_ids_json,
                    metadata_json = excluded.metadata_json,
                    updated_at = excluded.updated_at
                """,
                (
                    str(session.id),
                    session.title,
                    session.description,
                    session.status.value,
                    session.notes,
                    json.dumps([t.model_dump() for t in session.tags]),
                    json.dumps(
                        [s.model_dump(mode="json") for s in session.sources]
                    ),
                    json.dumps([str(k) for k in session.knowledge_items]),
                    json.dumps(session.metadata),
                    session.created_at.isoformat(),
                    session.updated_at.isoformat(),
                ),
            )
            await db.commit()

    @staticmethod
    def _row_to_session(row: dict) -> ResearchSession:
        tags_data = json.loads(row.get("tags_json", "[]"))
        sources_data = json.loads(row.get("sources_json", "[]"))
        ki_ids = json.loads(row.get("knowledge_item_ids_json", "[]"))

        return ResearchSession(
            id=UUID(row["id"]),
            title=row["title"],
            description=row.get("description"),
            status=ResearchSessionStatus(row["status"]),
            notes=row.get("notes", ""),
            tags=[Tag(**t) for t in tags_data],
            sources=[Source(**s) for s in sources_data],
            knowledge_items=[UUID(k) for k in ki_ids],
            metadata=json.loads(row.get("metadata_json", "{}")),
            created_at=datetime.fromisoformat(row["created_at"]),
            updated_at=datetime.fromisoformat(row["updated_at"]),
        )
