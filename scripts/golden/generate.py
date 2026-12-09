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
            "identical",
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
            "identical",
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
        finally:
            web_server.shutdown()
            web_server.server_close()
            web_thread.join(timeout=2)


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
    make_mcp_cases(manifest)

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
