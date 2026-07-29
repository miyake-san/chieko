"""Structural guardrail: enforce a per-MCP-server tool budget (ADR-001).

ADR-001 (Modular Platform Architecture) recommends the multi-server MCP topology
on the explicit condition that server growth is *structurally* bounded by a
CI-enforced tool budget: past roughly 10-20 tools, LLM agents measurably degrade
at tool selection, and nothing else in the codebase prevents a single server
from silently growing past that ceiling over time.

This test statically parses each server's `list_tools()` implementation via the
`ast` module rather than importing/instantiating the server, so the guardrail
keeps working even if the installed `mcp` SDK's runtime API drifts from the
decorator-based pattern the servers currently use.
"""

from __future__ import annotations

import ast
from pathlib import Path

import pytest

# Per ADR-001's Recommended Option and Skeptical Review: "stay under ~10-20
# tools per server". 20 is the upper bound of that explicitly stated range.
MAX_TOOLS_PER_SERVER = 20

REPO_ROOT = Path(__file__).resolve().parents[2]


def _discover_server_files() -> list[Path]:
    """Find every MCP server module under mcp/<server>/<package>/server.py."""
    return sorted(REPO_ROOT.glob("mcp/*/*/server.py"))


def _count_declared_tools(source: str) -> int:
    """Count `types.Tool(...)` call expressions declared in `list_tools()`.

    Every Chieko MCP server registers its tools via a `@server.list_tools()`
    decorated function that returns a list of `types.Tool(...)` instances
    (see e.g. mcp/knowledge-server/chieko_knowledge_server/server.py).
    """
    tree = ast.parse(source)
    tool_count = 0
    found_list_tools = False
    for node in ast.walk(tree):
        if (
            isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
            and node.name == "list_tools"
        ):
            found_list_tools = True
            for call in ast.walk(node):
                if (
                    isinstance(call, ast.Call)
                    and isinstance(call.func, ast.Attribute)
                    and call.func.attr == "Tool"
                ):
                    tool_count += 1
    if not found_list_tools:
        raise AssertionError("No `list_tools()` function found in module")
    return tool_count


class TestMcpToolBudget:
    """Enforces ADR-001's CI tool-count guardrail across all MCP servers."""

    def test_discovers_mcp_servers(self) -> None:
        """Guard against the glob silently matching nothing."""
        servers = _discover_server_files()
        assert len(servers) >= 1, "Expected to find MCP server modules under mcp/"

    @pytest.mark.parametrize(
        "server_path",
        _discover_server_files(),
        ids=lambda p: p.relative_to(REPO_ROOT).as_posix(),
    )
    def test_server_stays_within_tool_budget(self, server_path: Path) -> None:
        source = server_path.read_text(encoding="utf-8")
        count = _count_declared_tools(source)
        assert count <= MAX_TOOLS_PER_SERVER, (
            f"{server_path.relative_to(REPO_ROOT)} declares {count} tools, "
            f"exceeding the ADR-001 budget of {MAX_TOOLS_PER_SERVER} per server. "
            "Split the server or trim its tool surface to protect agent "
            "tool-selection quality."
        )
