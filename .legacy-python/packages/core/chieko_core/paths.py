"""Path confinement shared by the MCP servers (ADR-013 R1; fixes MCP-1/2/3).

The legacy servers built paths with ``root / user_input`` and, in the filesystem
server, checked containment with a **string prefix** comparison, which accepts
sibling directories that share the same prefix (``/vault`` vs ``/vault-evil``).
``safe_join`` replaces both patterns:

* refuses absolute paths, ``..`` components, backslashes and NUL bytes;
* resolves the result (following symlinks, including a symlinked parent of a
  not-yet-existing file) and compares by **path components** with
  ``Path.is_relative_to``, never by string prefix;
* never returns a path outside ``root``.

Known limit: the check and the actual use of the path are separate syscalls, so
a symlink swapped in between (TOCTOU) is not detected. That is acceptable for a
single-user local tool and documented in ADR-013.
"""

from __future__ import annotations

from pathlib import Path

__all__ = ["UnsafePathError", "safe_join"]


class UnsafePathError(PermissionError):
    """Raised when a requested relative path escapes its allowed root."""


def safe_join(root: str | Path, relative: str) -> Path:
    """Resolve ``relative`` inside ``root`` or raise :class:`UnsafePathError`.

    Args:
        root: Directory the caller is allowed to touch.
        relative: Untrusted path supplied by an MCP client.

    Returns:
        The absolute, symlink-resolved path of the target. The target itself
        does not need to exist, but nothing in its existing prefix may escape
        ``root``.
    """
    if not isinstance(relative, str):
        raise UnsafePathError(
            f"Path must be a string, got {type(relative).__name__}."
        )
    if "\x00" in relative:
        raise UnsafePathError("Path contains a NUL byte.")
    if "\\" in relative:
        raise UnsafePathError(
            f"Path '{relative}' contains a backslash; use '/' separators."
        )

    candidate = Path(relative)
    if candidate.is_absolute():
        raise UnsafePathError(
            f"Path '{relative}' is absolute; only paths inside the root are allowed."
        )
    if ".." in candidate.parts:
        raise UnsafePathError(
            f"Path '{relative}' contains '..'; traversal is not allowed."
        )

    root_path = Path(root).expanduser().resolve()
    try:
        resolved = (root_path / candidate).resolve()
    except OSError as exc:  # pragma: no cover - platform dependent
        raise UnsafePathError(f"Cannot resolve path '{relative}': {exc}") from exc

    if resolved != root_path and not resolved.is_relative_to(root_path):
        raise UnsafePathError(
            f"Path '{relative}' resolves outside the allowed root."
        )
    return resolved
