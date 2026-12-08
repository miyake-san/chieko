"""Chieko MCP Research Server - exposes research workflow tools."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import mcp.server.stdio
import mcp.types as types
from mcp.server import Server

from chieko_core.config import ChiekoConfig
from chieko_research_engine.session import ResearchSessionManager
from chieko_research_engine.collector import SourceCollector
from chieko_research_engine.reporter import ReportGenerator


def create_server() -> Server:
    """Create and configure the Chieko Research MCP Server."""
    config = ChiekoConfig()
    config.ensure_dirs()

    session_manager = ResearchSessionManager(config.db_path)
    collector = SourceCollector()
    reporter = ReportGenerator()

    server = Server("chieko-research-server")

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name="create_research_session",
                description="Create a new research session to organize your research.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "title": {"type": "string", "description": "Session title"},
                        "description": {
                            "type": "string",
                            "description": "Session description",
                        },
                    },
                    "required": ["title"],
                },
            ),
            types.Tool(
                name="list_research_sessions",
                description="List all research sessions.",
                inputSchema={"type": "object", "properties": {}},
            ),
            types.Tool(
                name="add_research_note",
                description="Add a note to a research session.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "session_id": {"type": "string"},
                        "note": {"type": "string"},
                    },
                    "required": ["session_id", "note"],
                },
            ),
            types.Tool(
                name="collect_source",
                description="Fetch a URL and add it as a source to a research session.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "session_id": {"type": "string"},
                        "url": {"type": "string"},
                    },
                    "required": ["session_id", "url"],
                },
            ),
            types.Tool(
                name="generate_research_report",
                description="Generate a Markdown research report for a session.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "session_id": {"type": "string"},
                    },
                    "required": ["session_id"],
                },
            ),
        ]

    @server.call_tool()
    async def call_tool(
        name: str, arguments: dict
    ) -> list[types.TextContent]:
        await session_manager.initialize()

        if name == "create_research_session":
            session = await session_manager.create_session(
                title=arguments["title"],
                description=arguments.get("description"),
            )
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        {"session_id": str(session.id), "title": session.title}
                    ),
                )
            ]

        elif name == "list_research_sessions":
            sessions = await session_manager.list_sessions()
            return [
                types.TextContent(
                    type="text",
                    text=json.dumps(
                        [
                            {
                                "id": str(s.id),
                                "title": s.title,
                                "status": s.status.value,
                                "source_count": len(s.sources),
                            }
                            for s in sessions
                        ]
                    ),
                )
            ]

        elif name == "add_research_note":
            from uuid import UUID

            session = await session_manager.add_note(
                UUID(arguments["session_id"]), arguments["note"]
            )
            return [
                types.TextContent(
                    type="text",
                    text=f"Note added to session '{session.title}'",
                )
            ]

        elif name == "collect_source":
            from uuid import UUID

            source = await collector.fetch_url(arguments["url"])
            session = await session_manager.add_source(
                UUID(arguments["session_id"]), source
            )
            return [
                types.TextContent(
                    type="text",
                    text=f"Source '{source.title}' added to session '{session.title}'",
                )
            ]

        elif name == "generate_research_report":
            from uuid import UUID

            session = await session_manager.get_session(
                UUID(arguments["session_id"])
            )
            if not session:
                return [
                    types.TextContent(
                        type="text", text="Session not found."
                    )
                ]
            report = reporter.generate(session)
            return [types.TextContent(type="text", text=report)]

        else:
            return [
                types.TextContent(
                    type="text", text=f"Unknown tool: {name}"
                )
            ]

    return server


def main() -> None:
    """Entry point for the Chieko Research MCP Server."""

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
