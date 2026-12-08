"""Chieko MCP Web Search Server - web search and page fetching tools."""

from __future__ import annotations

import asyncio
import json

import mcp.server.stdio
import mcp.types as types
from mcp.server import Server

from chieko_research_engine.collector import SourceCollector


def create_server() -> Server:
    """Create and configure the Chieko Web Search MCP Server."""
    collector = SourceCollector()
    server = Server("chieko-web-search-server")

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name="fetch_page",
                description=(
                    "Fetch the content of a web page and return its text, "
                    "title, and metadata."
                ),
                inputSchema={
                    "type": "object",
                    "properties": {
                        "url": {
                            "type": "string",
                            "description": "The URL to fetch",
                        },
                    },
                    "required": ["url"],
                },
            ),
        ]

    @server.call_tool()
    async def call_tool(
        name: str, arguments: dict
    ) -> list[types.TextContent]:
        if name == "fetch_page":
            try:
                source = await collector.fetch_url(arguments["url"])
                return [
                    types.TextContent(
                        type="text",
                        text=json.dumps(
                            {
                                "title": source.title,
                                "url": source.url,
                                "author": source.author,
                                "content": (source.raw_content or "")[:5000],
                                "accessed_at": source.accessed_at.isoformat(),
                            }
                        ),
                    )
                ]
            except Exception as exc:  # noqa: BLE001
                return [
                    types.TextContent(
                        type="text",
                        text=json.dumps({"error": str(exc)}),
                    )
                ]
        else:
            return [
                types.TextContent(type="text", text=f"Unknown tool: {name}")
            ]

    return server


def main() -> None:
    """Entry point for the Chieko Web Search MCP Server."""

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
