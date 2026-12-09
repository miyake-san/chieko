"""Example: Research Workflow with Chieko.

This example demonstrates a complete research workflow:
1. Create a research session
2. Add knowledge items to the vault
3. Collect web sources
4. Generate a research report
"""

from __future__ import annotations

import asyncio
from pathlib import Path
from uuid import UUID


async def run_research_workflow(tmp_vault: Path) -> None:
    """Demonstrate a complete Chieko research workflow."""
    from chieko_core.config import ChiekoConfig
    from chieko_core.models import KnowledgeItem, Tag
    from chieko_knowledge_base.vault import KnowledgeVault
    from chieko_research_engine.session import ResearchSessionManager
    from chieko_research_engine.reporter import ReportGenerator
    from chieko_research_engine.citations import CitationTracker

    # Initialize components
    config = ChiekoConfig(
        vault_path=tmp_vault / "vault",
        db_path=tmp_vault / "chieko.db",
    )
    config.ensure_dirs()

    vault = KnowledgeVault(config.vault_path, config.db_path)
    await vault.initialize()

    session_manager = ResearchSessionManager(config.db_path)
    await session_manager.initialize()

    # Step 1: Create a research session
    print("📋 Creating research session...")
    session = await session_manager.create_session(
        title="MCP Ecosystem Survey",
        description="Survey of the Model Context Protocol ecosystem",
    )
    print(f"  Session ID: {session.id}")

    # Step 2: Add knowledge items
    print("\n📚 Adding knowledge items to vault...")
    items = [
        KnowledgeItem(
            title="MCP Overview",
            content=(
                "The Model Context Protocol (MCP) is an open standard for "
                "connecting AI assistants to the systems where data lives. "
                "It provides a universal interface between AI models and external "
                "tools, data sources, and services.\n\n"
                "Key components:\n"
                "- **Servers**: Expose tools and resources\n"
                "- **Clients**: AI assistants that consume MCP servers\n"
                "- **Protocol**: JSON-RPC based communication"
            ),
            summary="Introduction to MCP",
            tags=[Tag(name="mcp"), Tag(name="ai"), Tag(name="protocol")],
        ),
        KnowledgeItem(
            title="Chieko Architecture",
            content=(
                "Chieko is a modular MCP-native knowledge platform. "
                "It uses a layered architecture:\n\n"
                "- Core: Models and interfaces\n"
                "- Knowledge Base: Markdown + SQLite storage\n"
                "- Research Engine: Session and citation management\n"
                "- MCP Servers: Expose all capabilities as MCP tools"
            ),
            summary="Chieko's modular architecture",
            tags=[Tag(name="chieko"), Tag(name="architecture"), Tag(name="mcp")],
        ),
    ]

    for item in items:
        saved = await vault.add_item(item)
        print(f"  ✓ Added: {saved.title}")

    # Step 3: Search the vault
    print("\n🔍 Searching vault for 'MCP'...")
    results = await vault.search("MCP", limit=5)
    for result in results:
        print(f"  - {result.title}")

    # Step 4: Add a manual source to the session
    print("\n📎 Adding sources to session...")
    from chieko_core.models import Source
    source = Source(
        title="MCP Official Documentation",
        url="https://modelcontextprotocol.io",
        source_type="web",
    )
    session = await session_manager.add_source(session.id, source)
    print(f"  ✓ Added source: {source.title}")

    # Step 5: Add research notes
    print("\n📝 Adding research notes...")
    session = await session_manager.add_note(
        session.id,
        "MCP is gaining wide adoption across AI tools. "
        "GitHub Copilot, Claude, and Cursor all support MCP. "
        "The ecosystem is growing rapidly with 100+ public servers.",
    )

    # Step 6: Generate report
    print("\n📄 Generating research report...")
    session_final = await session_manager.get_session(session.id)
    if session_final:
        reporter = ReportGenerator()
        report = reporter.generate(session_final)
        print("\n" + "=" * 60)
        print(report[:1000] + "..." if len(report) > 1000 else report)
        print("=" * 60)

    print("\n✅ Workflow complete!")


if __name__ == "__main__":
    import tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        asyncio.run(run_research_workflow(Path(tmpdir)))
