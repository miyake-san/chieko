"""Research report generation from sessions."""

from __future__ import annotations

from datetime import UTC, datetime

from chieko_core.models import ResearchSession
from chieko_research_engine.citations import CitationTracker


class ReportGenerator:
    """Generates Markdown research reports from research sessions."""

    def generate(self, session: ResearchSession) -> str:
        """Generate a structured Markdown research report from a session."""
        tracker = CitationTracker()
        for source in session.sources:
            tracker.add_source(source)

        lines: list[str] = [
            f"# Research Report: {session.title}",
            "",
            f"> Generated: {datetime.now(UTC).strftime('%Y-%m-%d %H:%M UTC')}",
            f"> Status: {session.status.value.title()}",
            "",
        ]

        if session.description:
            lines += ["## Overview", "", session.description, ""]

        if session.tags:
            tag_str = " ".join(f"`{t.name}`" for t in session.tags)
            lines += [f"**Tags:** {tag_str}", ""]

        if session.notes:
            lines += ["## Research Notes", "", session.notes, ""]

        if session.sources:
            lines += ["## Sources Collected", ""]
            for i, source in enumerate(session.sources, 1):
                url_part = f" — [{source.url}]({source.url})" if source.url else ""
                accessed = source.accessed_at.strftime("%Y-%m-%d")
                lines.append(
                    f"{i}. **{source.title}**{url_part} *(accessed {accessed})*"
                )
            lines += ["", tracker.format_bibliography()]

        lines += [
            "",
            "---",
            f"*Session ID: {session.id}*",
        ]

        return "\n".join(lines)

    def generate_summary(self, session: ResearchSession) -> str:
        """Generate a short executive summary of a research session."""
        source_count = len(session.sources)
        tag_str = (
            ", ".join(t.name for t in session.tags) if session.tags else "none"
        )
        return (
            f"# {session.title} — Summary\n\n"
            f"**Status:** {session.status.value}\n"
            f"**Tags:** {tag_str}\n"
            f"**Sources:** {source_count}\n\n"
            f"{session.description or 'No description provided.'}"
        )
