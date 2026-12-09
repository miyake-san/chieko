"""Tests for citation tracking and report generation."""

from __future__ import annotations

from datetime import datetime

import pytest

from chieko_core.models import ResearchSession, Source, Tag
from chieko_research_engine.citations import CitationTracker
from chieko_research_engine.reporter import ReportGenerator


class TestCitationTracker:
    def test_add_source(self) -> None:
        tracker = CitationTracker()
        source = Source(title="Test Paper", url="https://arxiv.org/test")
        key = tracker.add_source(source)
        assert key is not None
        assert tracker.get_citation(key) == source

    def test_format_bibliography_apa(self) -> None:
        tracker = CitationTracker()
        source = Source(
            title="MCP Specification",
            url="https://spec.modelcontextprotocol.io",
            author="Anthropic",
            published_at=datetime(2024, 1, 1),
        )
        tracker.add_source(source)
        bib = tracker.format_bibliography(style="apa")
        assert "MCP Specification" in bib
        assert "Anthropic" in bib

    def test_list_sources(self) -> None:
        tracker = CitationTracker()
        sources = [
            Source(title=f"Source {i}") for i in range(3)
        ]
        for s in sources:
            tracker.add_source(s)
        assert len(tracker.list_sources()) == 3


class TestReportGenerator:
    def test_generate_report(self) -> None:
        session = ResearchSession(
            title="AI Research 2024",
            description="Comprehensive AI landscape study",
            tags=[Tag(name="ai"), Tag(name="research")],
        )
        source = Source(title="AI Overview", url="https://example.com/ai")
        session.sources.append(source)
        session.notes = "Key finding: AI is transforming research."

        reporter = ReportGenerator()
        report = reporter.generate(session)

        assert "AI Research 2024" in report
        assert "AI Overview" in report
        assert "AI is transforming research" in report

    def test_generate_summary(self) -> None:
        session = ResearchSession(
            title="Quick Summary Test",
            description="A short test",
        )
        reporter = ReportGenerator()
        summary = reporter.generate_summary(session)
        assert "Quick Summary Test" in summary
        assert "active" in summary.lower()
