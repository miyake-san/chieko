"""Chieko MCP Filesystem Server - safe filesystem operations for AI agents."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import mcp.server.stdio
import mcp.types as types
from chieko_core.config import ChiekoConfig
from chieko_core.paths import safe_join
from mcp.server import Server


def create_server(allowed_root: Path | None = None) -> Server:
    """Create and configure the Chieko Filesystem MCP Server.

    Args:
        allowed_root: Root directory that agents are allowed to access.
                      Defaults to the configured vault_path.
    """
    config = ChiekoConfig()
    root = allowed_root or config.vault_path
    root = root.expanduser().resolve()

    server = Server("chieko-filesystem-server")

    def _safe_path(relative: str) -> Path:
        """Resolve a relative path under root, rejecting traversal attempts.

        MCP-3: delegated to the shared ``safe_join`` so containment is decided by
        path components instead of a string prefix (``/vault`` vs ``/vault-evil``).
        """
        return safe_join(root, relative)

    @server.list_tools()
    async def list_tools() -> list[types.Tool]:
        return [
            types.Tool(
                name="read_file",
                description="Read a file from the allowed filesystem root.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Relative file path"},
                    },
                    "required": ["path"],
                },
            ),
            types.Tool(
                name="write_file",
                description="Write content to a file in the allowed filesystem root.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                        "content": {"type": "string"},
                    },
                    "required": ["path", "content"],
                },
            ),
            types.Tool(
                name="list_files",
                description="List files in a directory under the allowed root.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "default": ".",
                            "description": "Relative directory path",
                        },
                    },
                },
            ),
            types.Tool(
                name="delete_file",
                description="Delete a file from the allowed filesystem root.",
                inputSchema={
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                    },
                    "required": ["path"],
                },
            ),
        ]

    @server.call_tool()
    async def call_tool(
        name: str, arguments: dict
    ) -> list[types.TextContent]:
        try:
            if name == "read_file":
                path = _safe_path(arguments["path"])
                content = path.read_text(encoding="utf-8")
                return [types.TextContent(type="text", text=content)]

            elif name == "write_file":
                path = _safe_path(arguments["path"])
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(arguments["content"], encoding="utf-8")
                return [
                    types.TextContent(
                        type="text", text=f"Written {path.stat().st_size} bytes."
                    )
                ]

            elif name == "list_files":
                rel_path = arguments.get("path", ".")
                path = _safe_path(rel_path)
                entries = [
                    {
                        "name": p.name,
                        "type": "directory" if p.is_dir() else "file",
                        "size": p.stat().st_size if p.is_file() else None,
                    }
                    for p in sorted(path.iterdir())
                ]
                return [
                    types.TextContent(
                        type="text", text=json.dumps(entries)
                    )
                ]

            elif name == "delete_file":
                path = _safe_path(arguments["path"])
                if path.exists():
                    path.unlink()
                    return [
                        types.TextContent(
                            type="text", text=f"Deleted '{arguments['path']}'."
                        )
                    ]
                return [
                    types.TextContent(
                        type="text", text=f"File '{arguments['path']}' not found."
                    )
                ]

            else:
                return [
                    types.TextContent(
                        type="text", text=f"Unknown tool: {name}"
                    )
                ]

        except PermissionError as exc:
            return [
                types.TextContent(
                    type="text", text=f"Permission denied: {exc}"
                )
            ]

    return server


def main() -> None:
    """Entry point for the Chieko Filesystem MCP Server."""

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
