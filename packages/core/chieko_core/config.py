"""Configuration management for the Chieko platform."""

from __future__ import annotations

from pathlib import Path

from pydantic import Field
from pydantic_settings import BaseSettings, SettingsConfigDict


class ChiekoConfig(BaseSettings):
    """Global configuration for the Chieko platform."""

    model_config = SettingsConfigDict(
        env_prefix="CHIEKO_",
        env_file=".env",
        env_file_encoding="utf-8",
    )

    # Storage
    vault_path: Path = Field(default=Path("~/.chieko/vault").expanduser())
    db_path: Path = Field(default=Path("~/.chieko/chieko.db").expanduser())

    # Search
    enable_vector_search: bool = False
    vector_db_provider: str = "chroma"  # chroma | weaviate | pinecone

    # Knowledge Graph
    enable_knowledge_graph: bool = False
    graph_db_provider: str = "networkx"  # networkx | neo4j

    # MCP
    mcp_host: str = "localhost"
    mcp_port: int = 8000

    # LLM
    llm_provider: str = "openai"  # openai | anthropic | ollama
    llm_model: str = "gpt-4o"
    llm_api_key: str | None = None

    # Obsidian
    obsidian_vault_path: Path | None = None

    # Logging
    log_level: str = "INFO"
    log_format: str = "json"  # json | console

    def ensure_dirs(self) -> None:
        """Create required directories if they don't exist."""
        self.vault_path.mkdir(parents=True, exist_ok=True)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
