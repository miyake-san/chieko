"""Chieko MCP Knowledge Server - exposes knowledge vault operations."""

from __future__ import annotations

import asyncio
import json

import mcp.server.stdio
import mcp.types as types
from mcp.server import Server

from chieko_core.config import ChiekoConfig
from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.vault import KnowledgeVault


def create_server() -> Server:
    """Create and configure the Chieko Knowledge MCP Server."""
    config = ChiekoConfig()
    config.ensure_dirs()
    vault = KnowledgeVault(config.vault_path, config.db_path)

    server = Server("chieko-knowledge-server")

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name="add_knowledge",
                description="Add a knowledge item to the Chieko vault.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "title": {"type": "string"},
                        "content": {"type": "string"},
                        "summary": {"type": "string"},
                        "tags": {
                            "type": "array",
                            "items": {"type": "string"},
                        },
                    },
                    "required": ["title", "content"],
                },
            ),
            types.Tool(
                name="search_knowledge",
                description="Full-text search the Chieko knowledge vault.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                        "limit": {"type": "integer", "default": 10},
                    },
                    "required": ["query"],
                },
            ),
            types.Tool(
                name="get_knowledge",
                description="Get a specific knowledge item by ID.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "item_id": {"type": "string"},
                    },
                    "required": ["item_id"],
                },
            ),
            types.Tool(
                name="list_knowledge",
                description="List knowledge items with optional pagination.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "offset": {"type": "integer", "default": 0},
                        "limit": {"type": "integer", "default": 20},
                    },
                },
            ),
        ]

    @server.call_tool()
    async def call_tool(
        name: str, arguments: dict
    ) -> list[types.TextContent]:
        await vault.initialize()

        if name == "add_knowledge":
            tags = [Tag(name=t) for t in arguments.get("tags", [])]
            item = KnowledgeItem(
                title=arguments["title"],
                content=arguments["content"],
                summary=arguments.get("summary"),
                tags=tags,
            )
            saved = await vault.add_item(item)
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        {"id": str(saved.id), "title": saved.title}
                    ),
                )
            ]

        elif name == "search_knowledge":
            items = await vault.search(
                arguments["query"],
                limit=arguments.get("limit", 10),
            )
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        [
                            {
                                "id": str(i.id),
                                "title": i.title,
                                "summary": i.summary,
                            }
                            for i in items
                        ]
                    ),
                )
            ]

        elif name == "get_knowledge":
            from uuid import UUID

            item = await vault.get_item(UUID(arguments["item_id"]))
            if not item:
                return [
                    types.TextContent(type="text", text="Item not found.")
                ]
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        {
                            "id": str(item.id),
                            "title": item.title,
                            "content": item.content,
                            "tags": [t.name for t in item.tags],
                        }
                    ),
                )
            ]

        elif name == "list_knowledge":
            items = await vault.list_items(
                offset=arguments.get("offset", 0),
                limit=arguments.get("limit", 20),
            )
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        [
                            {"id": str(i.id), "title": i.title}
                            for i in items
                        ]
                    ),
                )
            ]

        else:
            return [
                types.TextContent(
                    type="text", text=f"Unknown tool: {name}"
                )
            ]

    return server


def main() -> None:
    """Entry point for the Chieko Knowledge MCP Server."""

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
