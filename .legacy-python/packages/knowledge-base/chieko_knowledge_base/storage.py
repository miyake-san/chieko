"""Markdown-first file storage for knowledge items."""

from __future__ import annotations

import re
from datetime import datetime
from pathlib import Path
from uuid import UUID

import frontmatter

from chieko_core.models import KnowledgeItem, Source, Tag


class MarkdownStorage:
    """Stores knowledge items as Markdown files with YAML frontmatter.

    This provides Obsidian-compatible vault storage with:
    - YAML frontmatter for metadata
    - Wikilink support ([[page-name]])
    - Tag support (#tag or frontmatter tags)
    """

    WIKILINK_PATTERN = re.compile(r"\[\[([^\]]+)\]\]")

    def __init__(self, vault_path: Path) -> None:
        self.vault_path = vault_path
        self.vault_path.mkdir(parents=True, exist_ok=True)

    def _item_path(self, item_id: UUID) -> Path:
        return self.vault_path / f"{item_id}.md"

    def _title_path(self, title: str) -> Path:
        slug = re.sub(r"[^\w\s-]", "", title.lower()).strip()
        slug = re.sub(r"[-\s]+", "-", slug)
        return self.vault_path / f"{slug}.md"

    def save(self, item: KnowledgeItem) -> Path:
        """Write a knowledge item to disk as a Markdown file."""
        meta: dict = {
            "id": str(item.id),
            "title": item.title,
            "created_at": item.created_at.isoformat(),
            "updated_at": item.updated_at.isoformat(),
            "tags": [t.name for t in item.tags],
            "sources": [
                {"title": s.title, "url": s.url} for s in item.sources
            ],
        }
        if item.summary:
            meta["summary"] = item.summary
        meta.update(item.frontmatter)

        post = frontmatter.Post(item.content, **meta)
        path = self._item_path(item.id)
        path.write_text(frontmatter.dumps(post), encoding="utf-8")
        return path

    def load(self, item_id: UUID) -> KnowledgeItem | None:
        """Load a knowledge item from disk."""
        path = self._item_path(item_id)
        if not path.exists():
            return None
        return self._parse_file(path)

    def load_by_title(self, title: str) -> KnowledgeItem | None:
        """Load a knowledge item by its title slug."""
        path = self._title_path(title)
        if not path.exists():
            return None
        return self._parse_file(path)

    def delete(self, item_id: UUID) -> bool:
        """Delete a knowledge item file."""
        path = self._item_path(item_id)
        if path.exists():
            path.unlink()
            return True
        return False

    def list_all(self) -> list[Path]:
        """List all markdown files in the vault."""
        return list(self.vault_path.glob("*.md"))

    def _parse_file(self, path: Path) -> KnowledgeItem:
        """Parse a markdown file into a KnowledgeItem."""
        post = frontmatter.load(str(path))
        meta = dict(post.metadata)

        tags = [
            Tag(name=t) for t in meta.pop("tags", []) if isinstance(t, str)
        ]
        raw_sources = meta.pop("sources", [])
        sources = [
            Source(
                title=s.get("title", "Unknown"),
                url=s.get("url"),
            )
            for s in raw_sources
            if isinstance(s, dict)
        ]

        item_id = UUID(meta.pop("id")) if "id" in meta else None
        title = meta.pop("title", path.stem)
        created_at_raw = meta.pop("created_at", None)
        updated_at_raw = meta.pop("updated_at", None)
        summary = meta.pop("summary", None)

        wikilinks = self.WIKILINK_PATTERN.findall(post.content)

        kwargs: dict = {
            "title": title,
            "content": post.content,
            "tags": tags,
            "sources": sources,
            "summary": summary,
            "wikilinks": wikilinks,
            "frontmatter": meta,
        }
        if item_id:
            kwargs["id"] = item_id
        if created_at_raw:
            kwargs["created_at"] = datetime.fromisoformat(created_at_raw)
        if updated_at_raw:
            kwargs["updated_at"] = datetime.fromisoformat(updated_at_raw)

        return KnowledgeItem(**kwargs)
