"""Tests for the shared ``safe_join`` helper (MCP-1/MCP-2/MCP-3)."""

from __future__ import annotations

import os
from pathlib import Path

import pytest
from chieko_core.paths import UnsafePathError, safe_join


@pytest.fixture
def root(tmp_path: Path) -> Path:
    vault = tmp_path / "vault"
    vault.mkdir()
    return vault


class TestAcceptsInsidePaths:
    def test_simple_file(self, root: Path) -> None:
        assert safe_join(root, "note.md") == root / "note.md"

    def test_nested_file_does_not_need_to_exist(self, root: Path) -> None:
        assert safe_join(root, "sub/dir/note.md") == root / "sub" / "dir" / "note.md"

    def test_current_directory(self, root: Path) -> None:
        assert safe_join(root, ".") == root

    def test_unicode_name(self, root: Path) -> None:
        assert safe_join(root, "notas/知恵.md") == root / "notas" / "知恵.md"

    def test_root_may_not_exist_yet(self, tmp_path: Path) -> None:
        target = tmp_path / "future"
        assert safe_join(target, "a.md") == target / "a.md"


class TestRejectsTraversal:
    @pytest.mark.parametrize(
        "relative",
        [
            "..",
            "../etc/passwd",
            "../../etc/passwd",
            "notes/../../etc/passwd",
            "./../escape.md",
        ],
    )
    def test_dot_dot_components(self, root: Path, relative: str) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, relative)

    def test_absolute_path(self, root: Path) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, "/etc/passwd")

    def test_absolute_path_from_tmp(self, root: Path, tmp_path: Path) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, str(tmp_path / "outside.md"))

    def test_backslash(self, root: Path) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, "..\\..\\windows\\system32")

    def test_nul_byte(self, root: Path) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, "note.md\x00.png")

    def test_non_string(self, root: Path) -> None:
        with pytest.raises(UnsafePathError):
            safe_join(root, 123)  # type: ignore[arg-type]


class TestRejectsSiblingPrefix:
    """MCP-3: ``startswith`` accepted ``/vault-evil`` for root ``/vault``."""

    def test_sibling_with_shared_prefix(self, root: Path, tmp_path: Path) -> None:
        sibling = tmp_path / "vault-evil"
        sibling.mkdir()
        (sibling / "secret.md").write_text("secret", encoding="utf-8")

        with pytest.raises(UnsafePathError):
            safe_join(root, "../vault-evil/secret.md")

    def test_prefix_comparison_would_have_passed(self, root: Path, tmp_path: Path) -> None:
        # Guard against a regression back to string prefixes: the naive check
        # ``str(path).startswith(str(root))`` is True for this sibling.
        sibling = (tmp_path / "vault-evil" / "secret.md").resolve()
        assert str(sibling).startswith(str(root.resolve()))
        with pytest.raises(UnsafePathError):
            safe_join(root, "../vault-evil/secret.md")


class TestRejectsSymlinkEscape:
    def test_symlinked_directory(self, root: Path, tmp_path: Path) -> None:
        outside = tmp_path / "outside"
        outside.mkdir()
        (outside / "secret.md").write_text("secret", encoding="utf-8")
        (root / "link").symlink_to(outside, target_is_directory=True)

        with pytest.raises(UnsafePathError):
            safe_join(root, "link/secret.md")

    def test_symlinked_file(self, root: Path, tmp_path: Path) -> None:
        outside = tmp_path / "outside.md"
        outside.write_text("secret", encoding="utf-8")
        (root / "note.md").symlink_to(outside)

        with pytest.raises(UnsafePathError):
            safe_join(root, "note.md")

    def test_symlink_inside_root_is_allowed(self, root: Path) -> None:
        (root / "real.md").write_text("ok", encoding="utf-8")
        (root / "alias.md").symlink_to(root / "real.md")
        assert safe_join(root, "alias.md").read_text(encoding="utf-8") == "ok"

    @pytest.mark.skipif(os.name == "nt", reason="symlink creation needs privileges")
    def test_dangling_symlink_escaping_root(self, root: Path, tmp_path: Path) -> None:
        (root / "broken.md").symlink_to(tmp_path / "missing.md")

        with pytest.raises(UnsafePathError):
            safe_join(root, "broken.md")
