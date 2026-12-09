"""Chieko MCP Obsidian Server - Obsidian vault read/write tools."""

from __future__ import annotations

import asyncio
import json

import frontmatter
import mcp.server.stdio
import mcp.types as types
from chieko_core.config import ChiekoConfig
from chieko_core.paths import safe_join
from chieko_knowledge_base.storage import MarkdownStorage
from mcp.server import Server


def create_server() -> Server:
    """Create and configure the Chieko Obsidian MCP Server."""
    config = ChiekoConfig()
    vault_path = config.obsidian_vault_path or config.vault_path
    vault_path = vault_path.expanduser()
    storage = MarkdownStorage(vault_path)

    server = Server("chieko-obsidian-server")

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name="list_vault_notes",
                description="List all Markdown notes in the Obsidian vault.",
                inputSchema={"type": "object", "properties": {}},
            ),
            types.Tool(
                name="read_vault_note",
                description="Read a note from the Obsidian vault by filename.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "filename": {
                            "type": "string",
                            "description": "Filename (e.g. 'My Note.md')",
                        },
                    },
                    "required": ["filename"],
                },
            ),
            types.Tool(
                name="write_vault_note",
                description=(
                    "Write or update a note in the Obsidian vault. "
                    "Supports YAML frontmatter and wikilinks."
                ),
                inputSchema={
                    "type": "object",
                    "properties": {
                        "filename": {"type": "string"},
                        "title": {"type": "string"},
                        "content": {"type": "string"},
                        "tags": {
                            "type": "array",
                            "items": {"type": "string"},
                        },
                        "aliases": {
                            "type": "array",
                            "items": {"type": "string"},
                        },
                    },
                    "required": ["filename", "content"],
                },
            ),
            types.Tool(
                name="search_vault",
                description="Search for notes in the vault by keyword.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                    },
                    "required": ["query"],
                },
            ),
        ]

    @server.call_tool()
    async def call_tool(
        name: str, arguments: dict
    ) -> list[types.TextContent]:
        if name == "list_vault_notes":
            files = storage.list_all()
            notes = [
                {"name": p.name, "size": p.stat().st_size} for p in files
            ]
            return [
                types.TextContent(type="text", text=json.dumps(notes))
            ]

        elif name == "read_vault_note":
            # MCP-1: confine to the vault instead of trusting the filename.
            path = safe_join(vault_path, arguments["filename"])
            if not path.exists():
                return [
                    types.TextContent(
                        type="text", text=f"Note '{arguments['filename']}' not found."
                    )
                ]
            post = frontmatter.load(str(path))
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        {
                            "frontmatter": dict(post.metadata),
                            "content": post.content,
                        }
                    ),
                )
            ]

        elif name == "write_vault_note":
            # MCP-2: confine writes to the vault (no arbitrary file overwrite).
            path = safe_join(vault_path, arguments["filename"])
            meta: dict = {}
            if "title" in arguments:
                meta["title"] = arguments["title"]
            if "tags" in arguments:
                meta["tags"] = arguments["tags"]
            if "aliases" in arguments:
                meta["aliases"] = arguments["aliases"]
            post = frontmatter.Post(arguments["content"], **meta)
            path.write_text(frontmatter.dumps(post), encoding="utf-8")
            return [
                types.TextContent(
                    type="text",
                    text=f"Written '{arguments['filename']}' to vault.",
                )
            ]

        elif name == "search_vault":
            query = arguments["query"].lower()
            results: list[dict] = []
            for path in storage.list_all():
                text = path.read_text(encoding="utf-8", errors="ignore").lower()
                if query in text:
                    results.append(
                        {"name": path.name, "path": str(path)}
                    )
            return [
                types.TextContent(type="text", text=json.dumps(results))
            ]

        else:
            return [
                types.TextContent(
                    type="text", text=f"Unknown tool: {name}"
                )
            ]

    return server


def main() -> None:
    """Entry point for the Chieko Obsidian MCP Server."""

    async def run() -> None:
        server = create_server()
        async with mcp.server.stdio.stdio_server() as (read_stream, write_stream):
            await server.run(
                read_stream,
                write_stream,
                server.create_initialization_options(),
            )

    asyncio.run(run())


if __name__ == "__main__":
    main()
