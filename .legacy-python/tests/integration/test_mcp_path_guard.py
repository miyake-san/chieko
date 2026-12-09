"""Regression tests for MCP-1/MCP-2/MCP-3 path traversal.

The handlers are exercised directly through the (legacy) decorator registration,
the same way ``scripts/golden/generate.py`` does it: the installed ``mcp`` 2.0.0
no longer exposes ``Server.list_tools``/``Server.call_tool``, so a tiny shim maps
the decorators onto attributes this test can call.
"""

from __future__ import annotations

import json
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from chieko_core.paths import UnsafePathError


def install_mcp_decorator_shim() -> None:
    """Expose legacy decorator registration on the installed MCP Server class."""
    from mcp.server import Server

    if not hasattr(Server, "list_tools"):

        def list_tools(self: Any) -> Callable[[Any], Any]:
            def decorator(function: Any) -> Any:
                self._test_list_tools = function
                return function

            return decorator

        Server.list_tools = list_tools
    if not hasattr(Server, "call_tool"):

        def call_tool(self: Any) -> Callable[[Any], Any]:
            def decorator(function: Any) -> Any:
                self._test_call_tool = function
                return function

            return decorator

        Server.call_tool = call_tool


async def call_tool(
    server: Any, name: str, arguments: dict[str, Any]
) -> list[Any]:
    return await server._test_call_tool(name, arguments)


def text_of(result: list[Any]) -> str:
    assert len(result) == 1
    return str(result[0].text)


@pytest.fixture
def obsidian_server(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> tuple[Path, Any]:
    install_mcp_decorator_shim()
    vault = tmp_path / "vault"
    vault.mkdir()
    monkeypatch.setenv("CHIEKO_VAULT_PATH", str(vault))
    monkeypatch.setenv("CHIEKO_DB_PATH", str(tmp_path / "chieko.db"))
    monkeypatch.delenv("CHIEKO_OBSIDIAN_VAULT_PATH", raising=False)

    from chieko_obsidian_server.server import create_server

    return vault, create_server()


@pytest.fixture
def filesystem_server(tmp_path: Path) -> tuple[Path, Any]:
    install_mcp_decorator_shim()
    vault = tmp_path / "vault"
    vault.mkdir()
    (tmp_path / "vault-evil").mkdir()

    from chieko_filesystem_server.server import create_server

    return vault, create_server(vault)


class TestObsidianReadTraversal:
    """MCP-1: arbitrary file read through ``read_vault_note``."""

    async def test_relative_traversal_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = obsidian_server
        secret = tmp_path / "secret.md"
        secret.write_text("TOP-SECRET", encoding="utf-8")

        with pytest.raises(UnsafePathError):
            await call_tool(server, "read_vault_note", {"filename": "../secret.md"})

    async def test_deep_traversal_is_refused(
        self, obsidian_server: tuple[Path, Any]
    ) -> None:
        _, server = obsidian_server
        with pytest.raises(UnsafePathError):
            await call_tool(
                server, "read_vault_note", {"filename": "../../../../etc/passwd"}
            )

    async def test_absolute_path_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = obsidian_server
        secret = tmp_path / "secret.md"
        secret.write_text("TOP-SECRET", encoding="utf-8")

        with pytest.raises(UnsafePathError):
            await call_tool(server, "read_vault_note", {"filename": str(secret)})

    async def test_backslash_is_refused(
        self, obsidian_server: tuple[Path, Any]
    ) -> None:
        _, server = obsidian_server
        with pytest.raises(UnsafePathError):
            await call_tool(
                server, "read_vault_note", {"filename": "..\\..\\secret.md"}
            )

    async def test_symlink_escape_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        vault, server = obsidian_server
        outside = tmp_path / "outside"
        outside.mkdir()
        (outside / "secret.md").write_text("TOP-SECRET", encoding="utf-8")
        (vault / "link").symlink_to(outside, target_is_directory=True)

        with pytest.raises(UnsafePathError):
            await call_tool(server, "read_vault_note", {"filename": "link/secret.md"})

    async def test_missing_note_keeps_old_message(
        self, obsidian_server: tuple[Path, Any]
    ) -> None:
        _, server = obsidian_server
        result = await call_tool(server, "read_vault_note", {"filename": "nao-existe.md"})
        assert text_of(result) == "Note 'nao-existe.md' not found."


class TestObsidianWriteTraversal:
    """MCP-2: arbitrary file write through ``write_vault_note``."""

    async def test_traversal_write_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = obsidian_server
        with pytest.raises(UnsafePathError):
            await call_tool(
                server,
                "write_vault_note",
                {"filename": "../pwned.md", "content": "pwned"},
            )
        assert not (tmp_path / "pwned.md").exists()

    async def test_absolute_write_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = obsidian_server
        target = tmp_path / "pwned.md"
        with pytest.raises(UnsafePathError):
            await call_tool(
                server,
                "write_vault_note",
                {"filename": str(target), "content": "pwned"},
            )
        assert not target.exists()

    async def test_symlink_write_is_refused(
        self, obsidian_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        vault, server = obsidian_server
        outside = tmp_path / "outside"
        outside.mkdir()
        (vault / "link").symlink_to(outside, target_is_directory=True)

        with pytest.raises(UnsafePathError):
            await call_tool(
                server,
                "write_vault_note",
                {"filename": "link/pwned.md", "content": "pwned"},
            )
        assert not (outside / "pwned.md").exists()

    async def test_normal_write_and_read_are_unchanged(
        self, obsidian_server: tuple[Path, Any]
    ) -> None:
        vault, server = obsidian_server
        written = await call_tool(
            server,
            "write_vault_note",
            {"filename": "nota.md", "title": "Nota", "content": "Corpo"},
        )
        assert text_of(written) == "Written 'nota.md' to vault."
        assert (vault / "nota.md").exists()

        read = await call_tool(server, "read_vault_note", {"filename": "nota.md"})
        payload = json.loads(text_of(read))
        assert payload["frontmatter"]["title"] == "Nota"
        assert payload["content"] == "Corpo"


class TestFilesystemTraversal:
    """MCP-3: sibling directories sharing the root prefix."""

    async def test_sibling_prefix_read_is_denied(
        self, filesystem_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = filesystem_server
        (tmp_path / "vault-evil" / "secret.txt").write_text("AAA", encoding="utf-8")

        result = await call_tool(
            server, "read_file", {"path": "../vault-evil/secret.txt"}
        )
        text = text_of(result)
        assert text.startswith("Permission denied:"), text
        assert "AAA" not in text

    async def test_naive_prefix_check_would_have_passed(
        self, tmp_path: Path
    ) -> None:
        root = (tmp_path / "vault").resolve()
        sibling = (tmp_path / "vault-evil" / "secret.txt").resolve()
        assert str(sibling).startswith(str(root))  # the old, broken check

    async def test_sibling_prefix_write_is_denied(
        self, filesystem_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = filesystem_server
        result = await call_tool(
            server,
            "write_file",
            {"path": "../vault-evil/pwned.txt", "content": "pwned"},
        )
        assert text_of(result).startswith("Permission denied:")
        assert not (tmp_path / "vault-evil" / "pwned.txt").exists()

    async def test_absolute_path_is_denied(
        self, filesystem_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = filesystem_server
        result = await call_tool(
            server, "read_file", {"path": str(tmp_path / "vault-evil" / "secret.txt")}
        )
        assert text_of(result).startswith("Permission denied:")

    async def test_symlink_escape_is_denied(
        self, filesystem_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        vault, server = filesystem_server
        (tmp_path / "outside.txt").write_text("TOP-SECRET", encoding="utf-8")
        (vault / "link.txt").symlink_to(tmp_path / "outside.txt")

        result = await call_tool(server, "read_file", {"path": "link.txt"})
        text = text_of(result)
        assert text.startswith("Permission denied:"), text
        assert "TOP-SECRET" not in text

    async def test_delete_outside_root_is_denied(
        self, filesystem_server: tuple[Path, Any], tmp_path: Path
    ) -> None:
        _, server = filesystem_server
        victim = tmp_path / "vault-evil" / "secret.txt"
        victim.write_text("AAA", encoding="utf-8")

        result = await call_tool(server, "delete_file", {"path": "../vault-evil/secret.txt"})
        assert text_of(result).startswith("Permission denied:")
        assert victim.exists()

    async def test_normal_operations_are_unchanged(
        self, filesystem_server: tuple[Path, Any]
    ) -> None:
        vault, server = filesystem_server
        written = await call_tool(
            server, "write_file", {"path": "note.txt", "content": "Olá"}
        )
        assert text_of(written) == f"Written {len('Olá'.encode())} bytes."
        assert (vault / "note.txt").read_text(encoding="utf-8") == "Olá"

        read = await call_tool(server, "read_file", {"path": "note.txt"})
        assert text_of(read) == "Olá"

        listing = await call_tool(server, "list_files", {})
        entries = json.loads(text_of(listing))
        assert [entry["name"] for entry in entries] == ["note.txt"]

        deleted = await call_tool(server, "delete_file", {"path": "note.txt"})
        assert text_of(deleted) == "Deleted 'note.txt'."
