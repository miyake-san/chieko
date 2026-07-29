"""Tag management for the knowledge base."""

from __future__ import annotations

from chieko_core.models import Tag
from chieko_knowledge_base.database import KnowledgeDatabase


class TagManager:
    """Manages tags in the Chieko knowledge base."""

    def __init__(self, database: KnowledgeDatabase) -> None:
        self.database = database

    async def create_tag(self, tag: Tag) -> Tag:
        """Create a new tag."""
        await self.database.upsert_tag(tag)
        return tag

    async def list_tags(self) -> list[Tag]:
        """List all available tags."""
        rows = await self.database.list_tags()
        return [
            Tag(
                name=row["name"],
                color=row.get("color"),
                description=row.get("description"),
            )
            for row in rows
        ]

    async def delete_tag(self, tag_name: str) -> bool:
        """Delete a tag by name."""
        return await self.database.delete_tag(tag_name)

    async def merge_tags(self, source: str, target: str) -> Tag:
        """Merge source tag into target tag.

        All items tagged with `source` will be re-tagged with `target`.
        The source tag is then deleted.
        """
        item_ids = await self.database.get_items_by_tag(source)
        target_tag_rows = await self.database.list_tags()
        target_tag_data = next(
            (r for r in target_tag_rows if r["name"] == target), None
        )
        target_tag = Tag(name=target) if not target_tag_data else Tag(**target_tag_data)

        for item_id in item_ids:
            async with __import__("aiosqlite").connect(
                self.database.db_path
            ) as db:
                await db.execute(
                    "INSERT OR IGNORE INTO item_tags (item_id, tag_name) VALUES (?, ?)",
                    (item_id, target),
                )
                await db.commit()

        await self.database.delete_tag(source)
        return target_tag
