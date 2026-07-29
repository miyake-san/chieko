"""SQLite metadata database for knowledge items."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any
from uuid import UUID

import aiosqlite

from chieko_core.models import Entity, KnowledgeItem, Relationship, Tag


class KnowledgeDatabase:
    """SQLite-backed metadata store for knowledge items.

    Provides fast lookup, tagging, and full-text search via FTS5.
    """

    def __init__(self, db_path: Path) -> None:
        self.db_path = db_path
        self.db_path.parent.mkdir(parents=True, exist_ok=True)

    async def initialize(self) -> None:
        """Create database schema if not present."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute("""
                CREATE TABLE IF NOT EXISTS knowledge_items (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    summary TEXT,
                    content TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    tags_json TEXT NOT NULL DEFAULT '[]',
                    sources_json TEXT NOT NULL DEFAULT '[]',
                    metadata_json TEXT NOT NULL DEFAULT '{}'
                )
            """)
            await db.execute("""
                CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts
                USING fts5(id UNINDEXED, title, content, summary)
            """)
            await db.execute("""
                CREATE TABLE IF NOT EXISTS tags (
                    name TEXT PRIMARY KEY,
                    color TEXT,
                    description TEXT
                )
            """)
            await db.execute("""
                CREATE TABLE IF NOT EXISTS item_tags (
                    item_id TEXT NOT NULL,
                    tag_name TEXT NOT NULL,
                    PRIMARY KEY (item_id, tag_name)
                )
            """)
            # Knowledge graph tables (ADR-003: graph-as-a-view over the relational
            # store, rather than a standalone second database).
            await db.execute("""
                CREATE TABLE IF NOT EXISTS graph_entities (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    entity_type TEXT NOT NULL,
                    description TEXT,
                    properties_json TEXT NOT NULL DEFAULT '{}',
                    source_ids_json TEXT NOT NULL DEFAULT '[]'
                )
            """)
            await db.execute("""
                CREATE TABLE IF NOT EXISTS graph_edges (
                    id TEXT PRIMARY KEY,
                    source_id TEXT NOT NULL,
                    target_id TEXT NOT NULL,
                    relationship_type TEXT NOT NULL,
                    weight REAL NOT NULL DEFAULT 1.0,
                    properties_json TEXT NOT NULL DEFAULT '{}',
                    evidence TEXT
                )
            """)
            await db.execute("""
                CREATE INDEX IF NOT EXISTS idx_graph_edges_source
                ON graph_edges(source_id)
            """)
            await db.execute("""
                CREATE INDEX IF NOT EXISTS idx_graph_edges_target
                ON graph_edges(target_id)
            """)
            await db.commit()

    async def upsert_item(self, item: KnowledgeItem) -> None:
        """Insert or update a knowledge item in the database."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                """
                INSERT INTO knowledge_items
                    (id, title, summary, content, created_at, updated_at,
                     tags_json, sources_json, metadata_json)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    summary = excluded.summary,
                    content = excluded.content,
                    updated_at = excluded.updated_at,
                    tags_json = excluded.tags_json,
                    sources_json = excluded.sources_json,
                    metadata_json = excluded.metadata_json
                """,
                (
                    str(item.id),
                    item.title,
                    item.summary,
                    item.content,
                    item.created_at.isoformat(),
                    item.updated_at.isoformat(),
                    json.dumps([t.model_dump() for t in item.tags]),
                    json.dumps(
                        [s.model_dump(mode="json") for s in item.sources]
                    ),
                    json.dumps(item.frontmatter),
                ),
            )
            # Update FTS index
            await db.execute(
                "DELETE FROM knowledge_fts WHERE id = ?", (str(item.id),)
            )
            await db.execute(
                "INSERT INTO knowledge_fts (id, title, content, summary) VALUES (?, ?, ?, ?)",
                (str(item.id), item.title, item.content, item.summary or ""),
            )
            # Update item_tags
            await db.execute(
                "DELETE FROM item_tags WHERE item_id = ?", (str(item.id),)
            )
            for tag in item.tags:
                await db.execute(
                    "INSERT OR IGNORE INTO item_tags (item_id, tag_name) VALUES (?, ?)",
                    (str(item.id), tag.name),
                )
            await db.commit()

    async def get_item_row(self, item_id: UUID) -> dict | None:
        """Get raw row for an item by ID."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            async with db.execute(
                "SELECT * FROM knowledge_items WHERE id = ?", (str(item_id),)
            ) as cursor:
                row = await cursor.fetchone()
                return dict(row) if row else None

    async def delete_item(self, item_id: UUID) -> bool:
        """Delete an item and its FTS entry."""
        async with aiosqlite.connect(self.db_path) as db:
            cursor = await db.execute(
                "DELETE FROM knowledge_items WHERE id = ?", (str(item_id),)
            )
            await db.execute(
                "DELETE FROM knowledge_fts WHERE id = ?", (str(item_id),)
            )
            await db.execute(
                "DELETE FROM item_tags WHERE item_id = ?", (str(item_id),)
            )
            await db.commit()
            return (cursor.rowcount or 0) > 0

    async def full_text_search(
        self, query: str, limit: int = 10
    ) -> list[str]:
        """Search using FTS5 and return matching item IDs."""
        async with aiosqlite.connect(self.db_path) as db:
            async with db.execute(
                "SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH ? LIMIT ?",
                (query, limit),
            ) as cursor:
                rows = await cursor.fetchall()
                return [row[0] for row in rows]

    async def get_items_by_tag(self, tag_name: str) -> list[str]:
        """Return item IDs that have the given tag."""
        async with aiosqlite.connect(self.db_path) as db:
            async with db.execute(
                "SELECT item_id FROM item_tags WHERE tag_name = ?", (tag_name,)
            ) as cursor:
                rows = await cursor.fetchall()
                return [row[0] for row in rows]

    async def list_item_ids(
        self, offset: int = 0, limit: int = 50
    ) -> list[str]:
        """List item IDs with pagination."""
        async with aiosqlite.connect(self.db_path) as db:
            async with db.execute(
                "SELECT id FROM knowledge_items ORDER BY updated_at DESC LIMIT ? OFFSET ?",
                (limit, offset),
            ) as cursor:
                rows = await cursor.fetchall()
                return [row[0] for row in rows]

    async def upsert_tag(self, tag: Tag) -> None:
        """Insert or update a tag in the tags table."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                """
                INSERT INTO tags (name, color, description)
                VALUES (?, ?, ?)
                ON CONFLICT(name) DO UPDATE SET
                    color = excluded.color,
                    description = excluded.description
                """,
                (tag.name, tag.color, tag.description),
            )
            await db.commit()

    async def list_tags(self) -> list[dict]:
        """List all tags."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            async with db.execute("SELECT * FROM tags ORDER BY name") as cursor:
                rows = await cursor.fetchall()
                return [dict(row) for row in rows]

    async def delete_tag(self, tag_name: str) -> bool:
        """Delete a tag and its associations."""
        async with aiosqlite.connect(self.db_path) as db:
            cursor = await db.execute(
                "DELETE FROM tags WHERE name = ?", (tag_name,)
            )
            await db.execute(
                "DELETE FROM item_tags WHERE tag_name = ?", (tag_name,)
            )
            await db.commit()
            return (cursor.rowcount or 0) > 0

    async def retag_item(self, item_id: str, tag_name: str) -> None:
        """Associate an item with a tag, ignoring the write if it already exists."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                "INSERT OR IGNORE INTO item_tags (item_id, tag_name) VALUES (?, ?)",
                (item_id, tag_name),
            )
            await db.commit()

    async def upsert_entity(self, entity: Entity) -> None:
        """Insert or update a knowledge-graph entity (ADR-003)."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                """
                INSERT INTO graph_entities
                    (id, name, entity_type, description, properties_json, source_ids_json)
                VALUES (?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    entity_type = excluded.entity_type,
                    description = excluded.description,
                    properties_json = excluded.properties_json,
                    source_ids_json = excluded.source_ids_json
                """,
                (
                    str(entity.id),
                    entity.name,
                    entity.entity_type,
                    entity.description,
                    json.dumps(entity.properties),
                    json.dumps([str(s) for s in entity.source_ids]),
                ),
            )
            await db.commit()

    async def list_entity_rows(self) -> list[dict[str, Any]]:
        """List all knowledge-graph entities as raw rows."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            async with db.execute("SELECT * FROM graph_entities") as cursor:
                rows = await cursor.fetchall()
                return [dict(row) for row in rows]

    async def add_edge(self, relationship: Relationship) -> None:
        """Insert or update a knowledge-graph edge (ADR-003)."""
        async with aiosqlite.connect(self.db_path) as db:
            await db.execute(
                """
                INSERT INTO graph_edges
                    (id, source_id, target_id, relationship_type, weight,
                     properties_json, evidence)
                VALUES (?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    source_id = excluded.source_id,
                    target_id = excluded.target_id,
                    relationship_type = excluded.relationship_type,
                    weight = excluded.weight,
                    properties_json = excluded.properties_json,
                    evidence = excluded.evidence
                """,
                (
                    str(relationship.id),
                    str(relationship.source_entity_id),
                    str(relationship.target_entity_id),
                    relationship.relationship_type,
                    relationship.weight,
                    json.dumps(relationship.properties),
                    relationship.evidence,
                ),
            )
            await db.commit()

    async def list_edge_rows(self) -> list[dict[str, Any]]:
        """List all knowledge-graph edges as raw rows."""
        async with aiosqlite.connect(self.db_path) as db:
            db.row_factory = aiosqlite.Row
            async with db.execute("SELECT * FROM graph_edges") as cursor:
                rows = await cursor.fetchall()
                return [dict(row) for row in rows]
