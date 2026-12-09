"""Citation tracking for research sessions."""

from __future__ import annotations

from chieko_core.models import Source


class CitationTracker:
    """Tracks and formats citations for research sessions."""

    def __init__(self) -> None:
        self._sources: dict[str, Source] = {}

    def add_source(self, source: Source) -> str:
        """Add a source and return its citation key."""
        key = self._make_key(source)
        # Ensure uniqueness by appending a counter if key is already in use
        if key in self._sources and self._sources[key].id != source.id:
            base_key = key
            counter = 2
            while key in self._sources and self._sources[key].id != source.id:
                key = f"{base_key}_{counter}"
                counter += 1
        self._sources[key] = source
        return key

    def get_citation(self, key: str) -> Source | None:
        """Get a source by its citation key."""
        return self._sources.get(key)

    def list_sources(self) -> list[Source]:
        """List all tracked sources."""
        return list(self._sources.values())

    def format_bibliography(self, style: str = "apa") -> str:
        """Format all sources as a bibliography."""
        lines = ["## References\n"]
        for i, source in enumerate(self._sources.values(), 1):
            if style == "apa":
                lines.append(self._format_apa(i, source))
            else:
                lines.append(self._format_plain(i, source))
        return "\n".join(lines)

    def _make_key(self, source: Source) -> str:
        """Create a short citation key from author/title/year."""
        parts = []
        if source.author:
            parts.append(source.author.split()[0].lower())
        elif source.title:
            parts.append(source.title.split()[0].lower())
        if source.published_at:
            parts.append(str(source.published_at.year))
        return "_".join(parts) if parts else str(source.id)[:8]

    @staticmethod
    def _format_apa(index: int, source: Source) -> str:
        author = source.author or "Unknown"
        year = (
            f"({source.published_at.year})"
            if source.published_at
            else "(n.d.)"
        )
        url_part = f" Retrieved from {source.url}" if source.url else ""
        return f"{index}. {author} {year}. *{source.title}*.{url_part}"

    @staticmethod
    def _format_plain(index: int, source: Source) -> str:
        url_part = f" <{source.url}>" if source.url else ""
        return f"{index}. {source.title}{url_part}"
