"""Unit tests for ChiekoConfig."""

from __future__ import annotations

from pathlib import Path

import pytest

from chieko_core.config import ChiekoConfig


class TestChiekoConfig:
    def test_default_config(self) -> None:
        config = ChiekoConfig()
        assert "chieko" in str(config.vault_path).lower()
        assert config.mcp_port == 8000
        assert config.log_level == "INFO"

    def test_vault_path_is_path(self) -> None:
        config = ChiekoConfig()
        assert isinstance(config.vault_path, Path)
        assert isinstance(config.db_path, Path)

    def test_ensure_dirs(self, tmp_path: Path) -> None:
        config = ChiekoConfig(
            vault_path=tmp_path / "vault",
            db_path=tmp_path / "db" / "chieko.db",
        )
        config.ensure_dirs()
        assert (tmp_path / "vault").exists()
        assert (tmp_path / "db").exists()
