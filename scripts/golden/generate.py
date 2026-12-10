#!/usr/bin/env python3
"""Generate deterministic golden outputs from the legacy Python implementation.

The legacy tree is an oracle and is never modified by this script.  The only
compatibility shim is for the installed ``mcp==2.0.0`` package: the legacy
servers still expose the old decorator API, so the shim records those real
closures and invokes them directly as requested by the migration task.
"""

from __future__ import annotations

import asyncio
import hashlib
import importlib
import json
import os
import re
import subprocess
import tempfile
import threading
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from uuid import UUID

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "tests" / "golden"
FIXED_NOW = datetime(2025, 3, 9, 14, 5, 59, tzinfo=UTC)
FIXED_PUBLISHED = datetime(2024, 6, 1, 0, 0, tzinfo=UTC)
UUID_COUNTER = 0


class FixedDateTime(datetime):
    """Datetime class whose ``now`` is fixed for legacy modules."""

    @classmethod
    def now(cls, tz: Any = None) -> datetime:
        if tz is None:
            return cls.fromtimestamp(FIXED_NOW.timestamp()).replace(tzinfo=None)
        return cls.fromtimestamp(FIXED_NOW.timestamp(), tz)


def deterministic_uuid4() -> UUID:
    """Return repeatable UUID-looking values for legacy default factories."""

    global UUID_COUNTER
    UUID_COUNTER += 1
    return UUID(f"00000000-0000-4000-8000-{UUID_COUNTER:012d}")


def reset_determinism() -> None:
    global UUID_COUNTER
    UUID_COUNTER = 0


def patch_legacy_clock_and_uuid() -> None:
    """Patch module globals after import without editing the legacy tree."""

    import uuid as uuid_module

    uuid_module.uuid4 = deterministic_uuid4

    modules = [
        importlib.import_module("chieko_core.models"),
        importlib.import_module("chieko_research_engine.reporter"),
        importlib.import_module("chieko_research_engine.collector"),
        importlib.import_module("chieko_research_engine.session"),
    ]
    for module in modules:
        if hasattr(module, "datetime"):
            module.datetime = FixedDateTime


def json_text(value: Any) -> str:
    return json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n"


def write_input(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json_text(value), encoding="utf-8")


def write_expected(path: Path, value: Any, is_json: bool) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if is_json:
        path.write_text(json_text(value), encoding="utf-8")
    else:
        path.write_text(value, encoding="utf-8")


def error_value(exc: BaseException) -> dict[str, str]:
    return {"error_type": type(exc).__name__, "error": str(exc)}


def fixed_uuid(number: int) -> UUID:
    return UUID(f"00000000-0000-4000-8000-{number:012d}")


def source_from_spec(spec: dict[str, Any]) -> Any:
    from chieko_core.models import Source

    published = spec.get("published_at")
    return Source(
        id=UUID(spec["id"]),
        title=spec["title"],
        url=spec.get("url"),
        author=spec.get("author"),
        published_at=(
            datetime.fromisoformat(published) if published is not None else None
        ),
        accessed_at=datetime.fromisoformat(spec.get("accessed_at", FIXED_NOW.isoformat())),
        source_type=spec.get("source_type", "web"),
        raw_content=spec.get("raw_content"),
        metadata=spec.get("metadata", {}),
    )


def item_from_spec(spec: dict[str, Any]) -> Any:
    """Build a legacy KnowledgeItem without relying on wall-clock/UUID defaults."""

    from chieko_core.models import KnowledgeItem, Tag

    return KnowledgeItem(
        id=UUID(spec["id"]),
        title=spec["title"],
        content=spec["content"],
        summary=spec.get("summary"),
        tags=[Tag(name=name) for name in spec.get("tags", [])],
        sources=[source_from_spec(source) for source in spec.get("sources", [])],
        created_at=datetime.fromisoformat(spec.get("created_at", FIXED_NOW.isoformat())),
        updated_at=datetime.fromisoformat(spec.get("updated_at", FIXED_NOW.isoformat())),
        frontmatter=spec.get("frontmatter", {}),
    )


def session_json(session: Any) -> Any:
    return session.model_dump(mode="json")


def session_from_spec(spec: dict[str, Any]) -> Any:
    from chieko_core.models import ResearchSession, ResearchSessionStatus, Tag

    return ResearchSession(
        id=UUID(spec["id"]),
        title=spec["title"],
        description=spec.get("description"),
        status=ResearchSessionStatus(spec.get("status", "active")),
        tags=[Tag(name=name) for name in spec.get("tags", [])],
        sources=[source_from_spec(source) for source in spec.get("sources", [])],
        notes=spec.get("notes", ""),
        created_at=datetime.fromisoformat(spec.get("created_at", FIXED_NOW.isoformat())),
        updated_at=datetime.fromisoformat(spec.get("updated_at", FIXED_NOW.isoformat())),
    )


def make_report_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_research_engine import reporter as reporter_module

    reporter_module.datetime = FixedDateTime
    generator = reporter_module.ReportGenerator()
    cases = [
        (
            "session-empty",
            {
                "id": str(fixed_uuid(101)),
                "title": "Vazio",
                "status": "active",
            },
            "identical",
        ),
        (
            "session-notes",
            {
                "id": str(fixed_uuid(102)),
                "title": "Pesquisa com notas",
                "description": "Descrição fixa.",
                "status": "completed",
                "tags": ["rust", "迁移"],
                "notes": "\n\n## 2025-01-01T00:00:00+00:00\nNota com unicode: café — 東京",
            },
            "identical",
        ),
        (
            "session-unicode",
            {
                "id": str(fixed_uuid(103)),
                "title": "安全 — शोध",
                "description": "説明 e ação.",
                "tags": ["é", "日本語"],
            },
            "identical",
        ),
        (
            "session-author-spaces",
            {
                "id": str(fixed_uuid(104)),
                "title": "RE-12",
                "sources": [
                    {
                        "id": str(fixed_uuid(105)),
                        "title": "Título válido",
                        "author": "   ",
                    }
                ],
            },
            "diverges:RE-12",
        ),
        (
            "session-many-sources",
            {
                "id": str(fixed_uuid(106)),
                "title": "Muitas fontes",
                "sources": [
                    {
                        "id": str(fixed_uuid(107)),
                        "title": "Alpha",
                        "author": "Ada Lovelace",
                        "published_at": FIXED_PUBLISHED.isoformat(),
                        "accessed_at": "2025-02-03T23:59:00+00:00",
                        "url": "https://example.test/a",
                    },
                    {
                        "id": str(fixed_uuid(108)),
                        "title": "Beta",
                        "author": "Ada Byron",
                        "published_at": FIXED_PUBLISHED.isoformat(),
                        "accessed_at": "2025-02-04T23:59:00+00:00",
                        "url": "https://example.test/b",
                    },
                    {
                        "id": str(fixed_uuid(109)),
                        "title": "Gamma",
                        "author": "Grace Hopper",
                        "published_at": "2023-01-01T00:00:00+00:00",
                        "accessed_at": "2025-02-05T23:59:00+00:00",
                    },
                ],
            },
            "identical",
        ),
    ]
    for name, input_value, expectation in cases:
        session = session_from_spec(input_value)
        try:
            generated = generator.generate(session)
            output: Any = {
                "generate": generated,
                "summary": generator.generate_summary(session),
            }
        except Exception as exc:  # RE-12 is an expected legacy failure.
            output = {
                "generate_error": error_value(exc),
                "summary": generator.generate_summary(session),
            }
        input_path = OUT / "report" / f"{name}.input.json"
        expected_path = OUT / "report" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "report",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def make_citation_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_research_engine.citations import CitationTracker

    input_value = {
        "sources": [
            {
                "id": str(fixed_uuid(201)),
                "title": "Rust Book",
                "author": "Steve Klabnik",
                "published_at": "2023-06-01T00:00:00+00:00",
                "url": "https://doc.rust-lang.org/book/",
            },
            {"id": str(fixed_uuid(202)), "title": "Sem Autor"},
            {
                "id": str(fixed_uuid(203)),
                "title": "Colisão",
                "author": "Steve Outra",
                "published_at": "2023-06-01T00:00:00+00:00",
            },
        ]
    }
    tracker = CitationTracker()
    sources = [source_from_spec(spec) for spec in input_value["sources"]]
    keys = [tracker.add_source(source) for source in sources]
    output = {
        "keys": keys,
        "apa": tracker.format_bibliography("apa"),
        "plain": tracker.format_bibliography("plain"),
        "unknown_style": tracker.format_bibliography("mla"),
        "source_count": len(tracker.list_sources()),
    }
    input_path = OUT / "citations" / "all-styles.input.json"
    expected_path = OUT / "citations" / "all-styles.expected.json"
    write_input(input_path, input_value)
    write_expected(expected_path, output, is_json=True)
    manifest.append(
        {
            "area": "citations",
            "case": "all-styles",
            "input": str(input_path.relative_to(OUT)),
            "expected": str(expected_path.relative_to(OUT)),
            "expect": "identical",
        }
    )


def make_markdown_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_knowledge_base.storage import MarkdownStorage
    from chieko_core.models import KnowledgeItem, Source, Tag

    cases = [
        (
            "without-summary-tags-sources",
            {
                "id": str(fixed_uuid(301)),
                "title": "Nota mínima",
                "content": "Corpo sem metadados opcionais.",
            },
            "diverges:FMT-1",
        ),
        (
            "with-summary-tags-sources",
            {
                "id": str(fixed_uuid(302)),
                "title": "Nota completa",
                "content": "# Corpo\n\nVeja [[outra|nota]].",
                "summary": "Resumo.",
                "tags": ["rust", "é"],
                "sources": [
                    {
                        "id": str(fixed_uuid(303)),
                        "title": "Fonte",
                        "url": "https://example.test/source",
                    }
                ],
                "frontmatter": {"author": "Ada", "custom": "valor"},
            },
            "diverges:FMT-1,FMT-2",
        ),
    ]
    for name, input_value, expectation in cases:
        item_kwargs: dict[str, Any] = {
            "id": UUID(input_value["id"]),
            "title": input_value["title"],
            "content": input_value["content"],
            "summary": input_value.get("summary"),
            "tags": [Tag(name=tag) for tag in input_value.get("tags", [])],
            "sources": [source_from_spec(s) for s in input_value.get("sources", [])],
            "created_at": FIXED_NOW,
            "updated_at": FIXED_NOW,
            "frontmatter": input_value.get("frontmatter", {}),
        }
        item = KnowledgeItem(**item_kwargs)
        with tempfile.TemporaryDirectory(prefix="chieko-golden-markdown-") as root:
            path = MarkdownStorage(Path(root)).save(item)
            output = {"filename": path.name, "text": path.read_text(encoding="utf-8")}
        input_path = OUT / "markdown" / f"{name}.input.json"
        expected_path = OUT / "markdown" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "markdown",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def make_extract_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_research_engine.collector import SourceCollector

    cases = [
        (
            "article",
            {
                "url": "https://example.test/article",
                "html": """
                    <html><head><title> Artigo </title>
                    <meta name="author" content="Ada Lovelace"></head>
                    <body><nav>menu</nav><article><h1>Olá</h1>
                    <p>Texto principal.</p><script>ignore()</script>
                    <style>.x{}</style><footer>fim</footer></article></body></html>
                """,
            },
            "identical",
        ),
        (
            "without-main",
            {
                "url": "https://example.test/no-main",
                "html": "<html><head><title>Sem main</title></head><body><p>Corpo</p></body></html>",
            },
            "identical",
        ),
        (
            "fragment-without-body",
            {
                "url": "https://example.test/fragment",
                "html": "<p>Fragmento sem body</p><script>ignore()</script>",
            },
            "diverges:RE-11",
        ),
        (
            "dropped-elements",
            {
                "url": "https://example.test/dropped",
                "html": "<body><header>header</header><main><nav>nav</nav><p>A</p><div><style>x</style>B</div><footer>footer</footer></main></body>",
            },
            "identical",
        ),
    ]
    collector = SourceCollector()
    for name, input_value, expectation in cases:
        source = collector._parse_html(input_value["url"], input_value["html"])
        output = {
            "title": source.title,
            "author": source.author,
            "text": source.raw_content or "",
        }
        input_path = OUT / "extract" / f"{name}.input.json"
        expected_path = OUT / "extract" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "extract",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def make_search_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_knowledge_base.vault import KnowledgeVault

    items = [
        {
            "id": str(fixed_uuid(501)),
            "title": "Rust ownership",
            "content": "Rust ownership and borrowing prevent data races.",
            "summary": "safe Rust",
            "tags": ["rust", "systems"],
        },
        {
            "id": str(fixed_uuid(502)),
            "title": "SQLite FTS",
            "content": "SQLite FTS5 indexes text for search.",
            "summary": "full text",
            "tags": ["database"],
        },
        {
            "id": str(fixed_uuid(503)),
            "title": "Rust and SQLite",
            "content": "A small Rust service can use SQLite.",
            "summary": None,
            "tags": ["rust", "database"],
        },
    ]
    cases = [
        ("normal-rust", "rust", "diverges:KB-2"),
        ("normal-multi-term", "Rust SQLite", "diverges:KB-2"),
        ("hostile-cpp", "C++", "diverges:KB-1"),
        ("hostile-hyphen", "foo-bar", "diverges:KB-1"),
        ("hostile-open-quote", '"aberta', "diverges:KB-1"),
        ("hostile-and", "AND", "diverges:KB-1"),
    ]

    async def execute(root: Path, query: str) -> dict[str, Any]:
        vault = KnowledgeVault(root / "vault", root / "knowledge.db")
        await vault.initialize()
        for spec in items:
            await vault.add_item(item_from_spec(spec))
        try:
            found = await vault.search(query, limit=10)
            return {"ids": [str(item.id) for item in found], "query": query}
        except Exception as exc:  # expected for raw FTS syntax errors
            return {"error": error_value(exc), "query": query}

    for name, query, expectation in cases:
        with tempfile.TemporaryDirectory(prefix="chieko-golden-search-") as root:
            output = asyncio.run(execute(Path(root), query))
        input_value = {"items": items, "query": query, "limit": 10}
        input_path = OUT / "search" / f"{name}.input.json"
        expected_path = OUT / "search" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "search",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def make_tag_cases(manifest: list[dict[str, Any]]) -> None:
    from chieko_core.models import Tag
    from chieko_knowledge_base.vault import KnowledgeVault

    async def execute_create(root: Path) -> dict[str, Any]:
        vault = KnowledgeVault(root / "vault", root / "knowledge.db")
        await vault.initialize()
        for tag in [
            Tag(name="rust", color="#ce422b", description="Rust language"),
            Tag(name="research"),
        ]:
            await vault.tag_manager.create_tag(tag)
        return {"tags": [tag.model_dump() for tag in await vault.tag_manager.list_tags()]}

    async def execute_merge(root: Path) -> dict[str, Any]:
        vault = KnowledgeVault(root / "vault", root / "knowledge.db")
        await vault.initialize()
        await vault.tag_manager.create_tag(Tag(name="target", color="#123456"))
        await vault.tag_manager.create_tag(Tag(name="source", description="old"))
        await vault.add_item(
            item_from_spec(
                {
                    "id": str(fixed_uuid(511)),
                    "title": "Tagged",
                    "content": "tagged content",
                    "tags": ["source", "target"],
                }
            )
        )
        merged = await vault.tag_manager.merge_tags("source", "target")
        after_merge = await vault.tag_manager.list_tags()
        deleted = await vault.tag_manager.delete_tag("target")
        after_delete = await vault.tag_manager.list_tags()
        row = await vault.database.get_item_row(fixed_uuid(511))
        return {
            "merged": merged.model_dump(),
            "after_merge": [tag.model_dump() for tag in after_merge],
            "deleted": deleted,
            "after_delete": [tag.model_dump() for tag in after_delete],
            "item_tags_json": row["tags_json"] if row else None,
        }

    async def execute_unregistered(root: Path) -> dict[str, Any]:
        vault = KnowledgeVault(root / "vault", root / "knowledge.db")
        await vault.initialize()
        await vault.add_item(
            item_from_spec(
                {
                    "id": str(fixed_uuid(512)),
                    "title": "Sem cadastro",
                    "content": "tag em uso",
                    "tags": ["implicit"],
                }
            )
        )
        return {"tags": [tag.model_dump() for tag in await vault.tag_manager.list_tags()]}

    cases = [
        ("create-list", execute_create, "identical"),
        ("merge-delete", execute_merge, "diverges:KB-7"),
        ("unregistered-in-use", execute_unregistered, "diverges:KB-8"),
    ]
    inputs = {
        "create-list": {"tags": [{"name": "rust", "color": "#ce422b", "description": "Rust language"}, {"name": "research"}]},
        "merge-delete": {"source": "source", "target": "target", "item_id": str(fixed_uuid(511))},
        "unregistered-in-use": {"item_id": str(fixed_uuid(512)), "tags": ["implicit"]},
    }
    for name, function, expectation in cases:
        with tempfile.TemporaryDirectory(prefix="chieko-golden-tags-") as root:
            output = asyncio.run(function(Path(root)))
        input_path = OUT / "tags" / f"{name}.input.json"
        expected_path = OUT / "tags" / f"{name}.expected.json"
        write_input(input_path, inputs[name])
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "tags",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def make_session_cases(manifest: list[dict[str, Any]]) -> None:
    import aiosqlite
    from chieko_core.models import Source, Tag
    from chieko_research_engine.session import ResearchSessionManager

    session_id = str(fixed_uuid(1))

    async def execute_mutations(root: Path) -> dict[str, Any]:
        reset_determinism()
        manager = ResearchSessionManager(root / "research.db")
        await manager.initialize()
        session = await manager.create_session(
            "Sessão de paridade", "descrição", [Tag(name="rust")]
        )
        source = Source(
            id=fixed_uuid(522),
            title="Fonte fixa",
            url="https://example.test/source",
            accessed_at=FIXED_NOW,
        )
        added_source = await manager.add_source(session.id, source)
        added_note = await manager.add_note(session.id, "Nota fixa")
        completed = await manager.complete_session(session.id)
        listed = await manager.list_sessions()
        return {
            "created": session_json(session),
            "add_source": session_json(added_source),
            "add_note": session_json(added_note),
            "complete": session_json(completed),
            "list": [session_json(item) for item in listed],
        }

    async def execute_missing_update(root: Path) -> dict[str, Any]:
        manager = ResearchSessionManager(root / "research.db")
        await manager.initialize()
        from chieko_core.models import ResearchSession

        missing = ResearchSession(
            id=fixed_uuid(523),
            title="Upsert silencioso",
            created_at=FIXED_NOW,
            updated_at=FIXED_NOW,
        )
        updated = await manager.update_session(missing)
        return {"updated": session_json(updated), "list": [session_json(item) for item in await manager.list_sessions()]}

    async def execute_invalid_status(root: Path) -> dict[str, Any]:
        manager = ResearchSessionManager(root / "research.db")
        await manager.initialize()
        from chieko_core.models import ResearchSession

        session = ResearchSession(id=fixed_uuid(524), title="Status ruim", created_at=FIXED_NOW, updated_at=FIXED_NOW)
        await manager.update_session(session)
        async with aiosqlite.connect(root / "research.db") as db:
            await db.execute("UPDATE research_sessions SET status = 'unknown' WHERE id = ?", (str(session.id),))
            await db.commit()
        try:
            await manager.list_sessions()
        except Exception as exc:
            return {"error": error_value(exc)}
        return {"error": None}

    cases = [
        ("mutations", execute_mutations, "identical", {"session_id": session_id}),
        ("update-missing", execute_missing_update, "diverges:RE-5", {"session_id": str(fixed_uuid(523))}),
        ("invalid-status", execute_invalid_status, "diverges:RE-4", {"session_id": str(fixed_uuid(524)), "status": "unknown"}),
    ]
    for name, function, expectation, input_value in cases:
        with tempfile.TemporaryDirectory(prefix="chieko-golden-sessions-") as root:
            output = asyncio.run(function(Path(root)))
        input_path = OUT / "sessions" / f"{name}.input.json"
        expected_path = OUT / "sessions" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "sessions",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def cli_result(result: Any, args: list[str]) -> dict[str, Any]:
    return {"args": args, "exit_code": result.exit_code, "output": result.output}


def make_cli_cases(manifest: list[dict[str, Any]]) -> None:
    from click.testing import CliRunner
    from chieko_cli.main import cli

    def execute(root: Path, calls: list[list[str]], reset: bool = True) -> dict[str, Any]:
        if reset:
            reset_determinism()
        env = {
            "CHIEKO_VAULT_PATH": str(root / "vault"),
            "CHIEKO_DB_PATH": str(root / "chieko.db"),
        }
        runner = CliRunner()
        results = []
        for args in calls:
            result = runner.invoke(cli, args, env=env)
            results.append(cli_result(result, args))
        return {"calls": results}

    long_title = "[bold]" + ("Título " * 20) + "[/bold]"
    cases = [
        (
            "knowledge-basic",
            [["knowledge", "add", "Nota", "Rust content", "--tags", "rust", "-t", "systems"], ["knowledge", "search", "missing"], ["knowledge", "list"]],
            "identical",
        ),
        (
            "research-basic",
            [["research", "new", "Sessão", "--description", "Descrição"], ["research", "report", str(fixed_uuid(1))]],
            "identical",
        ),
        ("research-list", [["research", "list"]], "identical"),
        ("rich-markup", [["knowledge", "add", "[bold]literal[/bold]", "corpo"]], "diverges:CLI-1"),
        (
            "report-wrap",
            [["research", "new", long_title], ["research", "report", str(fixed_uuid(1))]],
            "diverges:CLI-2",
        ),
        ("missing-session", [["research", "report", str(fixed_uuid(599))]], "diverges:CLI-3"),
    ]
    for name, calls, expectation in cases:
        with tempfile.TemporaryDirectory(prefix="chieko-golden-cli-") as root:
            output = execute(Path(root), calls)
        input_path = OUT / "cli" / f"{name}.input.json"
        expected_path = OUT / "cli" / f"{name}.expected.json"
        write_input(input_path, {"calls": calls})
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "cli",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def response_value(response: Any) -> Any:
    try:
        return response.json()
    except ValueError:
        return response.text


def make_web_cases(manifest: list[dict[str, Any]]) -> None:
    from fastapi.testclient import TestClient

    normal_calls = [
        {"method": "GET", "path": "/health"},
        {"method": "POST", "path": "/knowledge", "json": {"title": "Rust", "content": "conteúdo", "summary": "resumo", "tags": ["rust"]}},
        {"method": "GET", "path": "/knowledge"},
        {"method": "GET", "path": "/knowledge/search?q=conte%C3%BAdo"},
        {"method": "GET", "path": f"/knowledge/{fixed_uuid(701)}"},
        {"method": "DELETE", "path": f"/knowledge/{fixed_uuid(701)}"},
    ]

    def execute_normal(root: Path) -> dict[str, Any]:
        os.environ["CHIEKO_VAULT_PATH"] = str(root / "vault")
        os.environ["CHIEKO_DB_PATH"] = str(root / "chieko.db")
        from chieko_web.app import create_app

        app = create_app()
        outputs = []
        with TestClient(app) as client:
            actual_id = None
            for call in normal_calls:
                path = call["path"]
                if actual_id is not None:
                    path = path.replace(str(fixed_uuid(701)), actual_id)
                response = client.request(call["method"], path, json=call.get("json"))
                value = response_value(response)
                if call["method"] == "POST":
                    actual_id = value.get("id")
                outputs.append({"method": call["method"], "path": call["path"], "status": response.status_code, "json": value})
        return {"calls": outputs}

    def execute_hostile(root: Path) -> dict[str, Any]:
        os.environ["CHIEKO_VAULT_PATH"] = str(root / "vault")
        os.environ["CHIEKO_DB_PATH"] = str(root / "chieko.db")
        from chieko_web.app import create_app

        app = create_app()
        with TestClient(app, raise_server_exceptions=False) as client:
            results = []
            for query in ["C++", "foo-bar", '"aberta', "AND"]:
                response = client.get("/knowledge/search", params={"q": query})
                results.append({"query": query, "status": response.status_code, "json": response_value(response)})
        return {"calls": results}

    def execute_validation(root: Path) -> dict[str, Any]:
        os.environ["CHIEKO_VAULT_PATH"] = str(root / "vault")
        os.environ["CHIEKO_DB_PATH"] = str(root / "chieko.db")
        from chieko_web.app import create_app

        app = create_app()
        paths = ["/knowledge?limit=0", "/knowledge?limit=101", "/knowledge?offset=-1", "/knowledge/search?q=x&limit=0", "/knowledge/not-a-uuid"]
        with TestClient(app, raise_server_exceptions=False) as client:
            results = []
            for path in paths:
                response = client.get(path)
                results.append({"path": path, "status": response.status_code, "json": response_value(response)})
        return {"calls": results}

    cases = [
        ("six-routes", execute_normal, {"calls": normal_calls}, "identical"),
        ("hostile-search", execute_hostile, {"queries": ["C++", "foo-bar", '"aberta', "AND"]}, "diverges:WEB-3"),
        ("validation", execute_validation, {"paths": ["/knowledge?limit=0", "/knowledge?limit=101", "/knowledge?offset=-1", "/knowledge/search?q=x&limit=0", "/knowledge/not-a-uuid"]}, "diverges:WEB-4"),
    ]
    for name, function, input_value, expectation in cases:
        with tempfile.TemporaryDirectory(prefix="chieko-golden-web-") as root:
            output = function(Path(root))
        input_path = OUT / "web" / f"{name}.input.json"
        expected_path = OUT / "web" / f"{name}.expected.json"
        write_input(input_path, input_value)
        write_expected(expected_path, output, is_json=True)
        manifest.append(
            {
                "area": "web",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": expectation,
            }
        )


def install_mcp_decorator_shim() -> None:
    """Expose legacy decorator registration on the installed MCP Server class."""

    from mcp.server import Server

    if not hasattr(Server, "list_tools"):

        def list_tools(self: Any) -> Any:
            def decorator(function: Any) -> Any:
                self._golden_list_tools = function
                return function

            return decorator

        setattr(Server, "list_tools", list_tools)
    if not hasattr(Server, "call_tool"):

        def call_tool(self: Any) -> Any:
            def decorator(function: Any) -> Any:
                self._golden_call_tool = function
                return function

            return decorator

        setattr(Server, "call_tool", call_tool)


def model_dump(value: Any) -> Any:
    if hasattr(value, "model_dump"):
        return value.model_dump(mode="json", exclude_none=True)
    if isinstance(value, list):
        return [model_dump(item) for item in value]
    return value


def replace_text(value: Any, replacements: dict[str, str]) -> Any:
    if isinstance(value, str):
        result = value
        for old, new in replacements.items():
            result = result.replace(old, new)
        return result
    if isinstance(value, list):
        return [replace_text(item, replacements) for item in value]
    if isinstance(value, dict):
        return {key: replace_text(item, replacements) for key, item in value.items()}
    return value


async def call_server(server: Any, calls: list[dict[str, Any]]) -> list[dict[str, Any]]:
    outputs = []
    for call in calls:
        result = await server._golden_call_tool(call["name"], call.get("arguments", {}))
        outputs.append({"name": call["name"], "output": model_dump(result)})
    return outputs


def call_with_env(
    overrides: dict[str, str | None], server: Any, calls: list[dict[str, Any]]
) -> list[dict[str, Any]]:
    """Roda `call_server` com variáveis de ambiente temporárias (`None` = remover) e restaura."""
    saved = {key: os.environ.get(key) for key in overrides}
    try:
        for key, value in overrides.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value
        return asyncio.run(call_server(server, calls))
    finally:
        for key, value in saved.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value


class LocalPageHandler(BaseHTTPRequestHandler):
    response_body = b"<html><head><title>Servidor local</title></head><body><main><p>Conteudo local</p></main></body></html>"

    def do_GET(self) -> None:  # noqa: N802
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(self.response_body)))
        self.end_headers()
        self.wfile.write(self.response_body)

    def log_message(self, format: str, *args: Any) -> None:
        return


def make_mcp_cases(manifest: list[dict[str, Any]]) -> None:
    install_mcp_decorator_shim()
    patch_legacy_clock_and_uuid()
    knowledge_module = importlib.import_module("chieko_knowledge_server.server")
    research_module = importlib.import_module("chieko_research_server.server")
    web_module = importlib.import_module("chieko_web_search_server.server")
    filesystem_module = importlib.import_module("chieko_filesystem_server.server")
    obsidian_module = importlib.import_module("chieko_obsidian_server.server")

    with tempfile.TemporaryDirectory(prefix="chieko-golden-mcp-") as root:
        root_path = Path(root)
        server_specs: list[tuple[str, dict[str, Any], Any, dict[str, str]]] = []

        reset_determinism()
        knowledge_root = root_path / "knowledge"
        os.environ["CHIEKO_VAULT_PATH"] = str(knowledge_root / "vault")
        os.environ["CHIEKO_DB_PATH"] = str(knowledge_root / "chieko.db")
        knowledge_id = str(fixed_uuid(1))
        knowledge_input = {
            "calls": [
                {
                    "name": "add_knowledge",
                    "arguments": {
                        "title": "Conhecimento",
                        "content": "Conteúdo MCP",
                        "summary": "Resumo",
                        "tags": ["rust", "mcp"],
                    },
                },
                {"name": "get_knowledge", "arguments": {"item_id": knowledge_id}},
                {"name": "search_knowledge", "arguments": {"query": "MCP"}},
                {"name": "list_knowledge", "arguments": {}},
            ]
        }
        server_specs.append(
            (
                "knowledge",
                knowledge_input,
                knowledge_module.create_server(),
                {str(knowledge_root): "<VAULT>"},
            )
        )

        reset_determinism()
        research_root = root_path / "research"
        os.environ["CHIEKO_VAULT_PATH"] = str(research_root / "vault")
        os.environ["CHIEKO_DB_PATH"] = str(research_root / "chieko.db")
        research_id = str(fixed_uuid(1))
        research_input = {
            "calls": [
                {
                    "name": "create_research_session",
                    "arguments": {"title": "Sessão", "description": "Descrição"},
                },
                {
                    "name": "add_research_note",
                    "arguments": {"session_id": research_id, "note": "Nota fixa"},
                },
                {"name": "list_research_sessions", "arguments": {}},
                {"name": "generate_research_report", "arguments": {"session_id": research_id}},
            ]
        }
        server_specs.append(
            (
                "research",
                research_input,
                research_module.create_server(),
                {str(research_root): "<VAULT>"},
            )
        )

        web_server = ThreadingHTTPServer(("127.0.0.1", 0), LocalPageHandler)
        web_thread = threading.Thread(target=web_server.serve_forever, daemon=True)
        web_thread.start()
        web_url = f"http://127.0.0.1:{web_server.server_address[1]}/article"
        web_input = {
            "calls": [{"name": "fetch_page", "arguments": {"url": "<LOCAL_WEB_SERVER>/article"}}]
        }
        server_specs.append(
            (
                "web-search",
                web_input,
                web_module.create_server(),
                {web_url: "<LOCAL_WEB_SERVER>/article"},
            )
        )

        reset_determinism()
        filesystem_root = root_path / "filesystem"
        filesystem_input = {
            "calls": [
                {"name": "write_file", "arguments": {"path": "note.txt", "content": "Olá"}},
                {"name": "read_file", "arguments": {"path": "note.txt"}},
                {"name": "list_files", "arguments": {}},
                {"name": "delete_file", "arguments": {"path": "note.txt"}},
                {"name": "list_files", "arguments": {}},
            ]
        }
        server_specs.append(
            (
                "filesystem",
                filesystem_input,
                filesystem_module.create_server(filesystem_root),
                {str(filesystem_root): "<VAULT>"},
            )
        )

        reset_determinism()
        obsidian_root = root_path / "obsidian"
        os.environ["CHIEKO_VAULT_PATH"] = str(obsidian_root)
        os.environ["CHIEKO_DB_PATH"] = str(obsidian_root / "chieko.db")
        obsidian_input = {
            "calls": [
                {
                    "name": "write_vault_note",
                    "arguments": {
                        "filename": "nota.md",
                        "title": "Nota",
                        "content": "Corpo [[outra]]",
                        "tags": ["rust"],
                        "aliases": ["N"],
                    },
                },
                {"name": "read_vault_note", "arguments": {"filename": "nota.md"}},
                {"name": "search_vault", "arguments": {"query": "corpo"}},
                {"name": "list_vault_notes", "arguments": {}},
            ]
        }
        server_specs.append(
            (
                "obsidian",
                obsidian_input,
                obsidian_module.create_server(),
                {str(obsidian_root): "<VAULT>"},
            )
        )

        try:
            for name, input_value, server, replacements in server_specs:
                reset_determinism()
                runtime_calls = input_value["calls"]
                if name == "web-search":
                    runtime_calls = json.loads(json.dumps(runtime_calls))
                    runtime_calls[0]["arguments"]["url"] = web_url
                if name == "web-search":
                    # O fixture é um servidor em 127.0.0.1. Após o hotfix RE-7 o legado recusa
                    # loopback por padrão; este caso valida a EXTRAÇÃO e o contrato da tool, não o
                    # SSRF, então o opt-in deliberado vale só durante esta chamada. A recusa
                    # padrão tem caso próprio ("web-search-private-blocked", abaixo).
                    output = call_with_env(
                        {"CHIEKO_ALLOW_PRIVATE_HOSTS": "1"}, server, runtime_calls
                    )
                else:
                    output = asyncio.run(call_server(server, runtime_calls))
                output = replace_text(output, replacements)
                input_path = OUT / "mcp" / f"{name}.input.json"
                expected_path = OUT / "mcp" / f"{name}.expected.json"
                write_input(input_path, input_value)
                write_expected(expected_path, output, is_json=True)
                manifest.append(
                    {
                        "area": "mcp",
                        "case": name,
                        "input": str(input_path.relative_to(OUT)),
                        "expected": str(expected_path.relative_to(OUT)),
                        "expect": "diverges:MCP-8" if name == "obsidian" else "identical",
                    }
                )

            # RE-7 (política padrão): o mesmo servidor local, SEM opt-in. O legado (pós-hotfix) e
            # o Rust recusam; o texto do erro difere (por isso `diverges:RE-7`), a recusa não.
            blocked_input = {
                "calls": [
                    {"name": "fetch_page", "arguments": {"url": "<LOCAL_WEB_SERVER>/article"}}
                ]
            }
            blocked_calls = json.loads(json.dumps(blocked_input["calls"]))
            blocked_calls[0]["arguments"]["url"] = web_url
            reset_determinism()
            blocked_output = call_with_env(
                {"CHIEKO_ALLOW_PRIVATE_HOSTS": None}, web_module.create_server(), blocked_calls
            )
            blocked_output = replace_text(
                blocked_output, {web_url: "<LOCAL_WEB_SERVER>/article"}
            )
            blocked_name = "web-search-private-blocked"
            input_path = OUT / "mcp" / f"{blocked_name}.input.json"
            expected_path = OUT / "mcp" / f"{blocked_name}.expected.json"
            write_input(input_path, blocked_input)
            write_expected(expected_path, blocked_output, is_json=True)
            manifest.append(
                {
                    "area": "mcp",
                    "case": blocked_name,
                    "input": str(input_path.relative_to(OUT)),
                    "expected": str(expected_path.relative_to(OUT)),
                    "expect": "diverges:RE-7",
                }
            )
        finally:
            web_server.shutdown()
            web_server.server_close()
            web_thread.join(timeout=2)


def python_tool_list(server: Any) -> list[dict[str, Any]]:
    result = asyncio.run(server._golden_list_tools())
    dumped = model_dump(result)
    return [
        {
            "name": tool["name"],
            "description": tool["description"],
            "inputSchema": tool["input_schema"],
        }
        for tool in dumped
    ]


def make_tools_list_cases(manifest: list[dict[str, Any]]) -> dict[str, list[dict[str, Any]]]:
    install_mcp_decorator_shim()
    modules = {
        "knowledge": importlib.import_module("chieko_knowledge_server.server"),
        "research": importlib.import_module("chieko_research_server.server"),
        "web-search": importlib.import_module("chieko_web_search_server.server"),
        "filesystem": importlib.import_module("chieko_filesystem_server.server"),
        "obsidian": importlib.import_module("chieko_obsidian_server.server"),
    }
    lists: dict[str, list[dict[str, Any]]] = {}
    for name, module in modules.items():
        server = module.create_server() if name != "filesystem" else module.create_server(Path(tempfile.mkdtemp(prefix="chieko-golden-tools-")))
        lists[name] = python_tool_list(server)
        input_path = OUT / "tools-list" / f"{name}.input.json"
        expected_path = OUT / "tools-list" / f"{name}.expected.json"
        write_input(input_path, {"server": name})
        write_expected(expected_path, lists[name], is_json=True)
        manifest.append(
            {
                "area": "tools-list",
                "case": name,
                "input": str(input_path.relative_to(OUT)),
                "expected": str(expected_path.relative_to(OUT)),
                "expect": "identical",
            }
        )
    return lists


def make_stdio_cases(
    manifest: list[dict[str, Any]], tools_lists: dict[str, list[dict[str, Any]]]
) -> None:
    """Record the Python tool call used by the real Rust stdio smoke tests."""

    install_mcp_decorator_shim()
    modules = {
        "knowledge": importlib.import_module("chieko_knowledge_server.server"),
        "research": importlib.import_module("chieko_research_server.server"),
        "web-search": importlib.import_module("chieko_web_search_server.server"),
        "filesystem": importlib.import_module("chieko_filesystem_server.server"),
        "obsidian": importlib.import_module("chieko_obsidian_server.server"),
    }
    binaries = {
        "knowledge": ("chieko-knowledge-server", "list_knowledge", {}),
        "research": ("chieko-research-server", "list_research_sessions", {}),
        "web-search": ("chieko-web-search-server", "fetch_page", {"url": "not-a-url"}),
        "filesystem": ("chieko-filesystem-server", "list_files", {}),
        "obsidian": ("chieko-obsidian-server", "list_vault_notes", {}),
    }
    with tempfile.TemporaryDirectory(prefix="chieko-golden-stdio-") as root:
        root_path = Path(root)
        for name, module in modules.items():
                reset_determinism()
                server_root = root_path / name
                server_root.mkdir(parents=True, exist_ok=True)
                os.environ["CHIEKO_VAULT_PATH"] = str(server_root / "vault")
                os.environ["CHIEKO_DB_PATH"] = str(server_root / "chieko.db")
                (server_root / "vault").mkdir(parents=True, exist_ok=True)
                if name == "filesystem":
                    server = module.create_server(server_root / "vault")
                else:
                    server = module.create_server()
                _, call_name, arguments = binaries[name]
                runtime_arguments = json.loads(json.dumps(arguments))
                output = asyncio.run(call_server(server, [{"name": call_name, "arguments": runtime_arguments}]))[0]
                output = replace_text(output, {str(server_root): "<VAULT>"})
                input_value = {
                    "initialize": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "clientInfo": {"name": "golden", "version": "1"},
                    },
                    "tools_call": {"name": call_name, "arguments": arguments},
                }
                expected = {"tools": tools_lists[name], "call": output}
                input_path = OUT / "stdio" / f"{name}.input.json"
                expected_path = OUT / "stdio" / f"{name}.expected.json"
                write_input(input_path, input_value)
                write_expected(expected_path, expected, is_json=True)
                manifest.append(
                    {
                        "area": "stdio",
                        "case": name,
                        "input": str(input_path.relative_to(OUT)),
                        "expected": str(expected_path.relative_to(OUT)),
                        "expect": "diverges:RE-7" if name == "web-search" else "identical",
                    }
                )


def read_existing_date(manifest_path: Path) -> str:
    if manifest_path.exists():
        try:
            value = json.loads(manifest_path.read_text(encoding="utf-8"))
            if isinstance(value.get("generated_at"), str):
                return value["generated_at"]
        except (OSError, ValueError):
            pass
    return datetime.now(UTC).date().isoformat()


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    manifest_path = OUT / "MANIFEST.json"
    manifest: list[dict[str, Any]] = []
    patch_legacy_clock_and_uuid()
    make_report_cases(manifest)
    make_citation_cases(manifest)
    make_markdown_cases(manifest)
    make_extract_cases(manifest)
    make_search_cases(manifest)
    make_tag_cases(manifest)
    make_session_cases(manifest)
    make_cli_cases(manifest)
    make_web_cases(manifest)
    make_mcp_cases(manifest)
    tools_lists = make_tools_list_cases(manifest)
    make_stdio_cases(manifest, tools_lists)

    head = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    lock_hash = hashlib.sha256((ROOT / ".legacy-python" / "uv.lock").read_bytes()).hexdigest()
    manifest_value = {
        "format": 1,
        "generated_at": read_existing_date(manifest_path),
        "git_head": head,
        "legacy_uv_lock_sha256": lock_hash,
        "cases": manifest,
    }
    manifest_path.write_text(json_text(manifest_value), encoding="utf-8")


if __name__ == "__main__":
    main()
