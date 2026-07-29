"""Chieko CLI - main entry point."""

from __future__ import annotations

import asyncio
from pathlib import Path

import click
from rich.console import Console
from rich.table import Table

from chieko_core.config import ChiekoConfig
from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.vault import KnowledgeVault
from chieko_research_engine.session import ResearchSessionManager
from chieko_research_engine.reporter import ReportGenerator

console = Console()


def get_config() -> ChiekoConfig:
    return ChiekoConfig()


@click.group()
@click.version_option(version="0.1.0", prog_name="chieko")
def cli() -> None:
    """Chieko (知恵庫) — AI-powered Research Operating System.

    Manage your knowledge vault, research sessions, and generate articles.
    """


# ── Knowledge commands ────────────────────────────────────────────────────────

@cli.group()
def knowledge() -> None:
    """Manage the knowledge vault."""


@knowledge.command("add")
@click.argument("title")
@click.argument("content")
@click.option("--tags", "-t", multiple=True, help="Tags to apply")
@click.option("--summary", "-s", default=None, help="Short summary")
def knowledge_add(
    title: str, content: str, tags: tuple[str, ...], summary: str | None
) -> None:
    """Add a knowledge item to the vault."""

    async def _run() -> None:
        config = get_config()
        config.ensure_dirs()
        vault = KnowledgeVault(config.vault_path, config.db_path)
        await vault.initialize()
        item = KnowledgeItem(
            title=title,
            content=content,
            summary=summary,
            tags=[Tag(name=t) for t in tags],
        )
        saved = await vault.add_item(item)
        console.print(
            f"[green]✓[/green] Added '[bold]{saved.title}[/bold]' ([dim]{saved.id}[/dim])"
        )

    asyncio.run(_run())


@knowledge.command("search")
@click.argument("query")
@click.option("--limit", "-l", default=10, help="Max results")
def knowledge_search(query: str, limit: int) -> None:
    """Search the knowledge vault."""

    async def _run() -> None:
        config = get_config()
        vault = KnowledgeVault(config.vault_path, config.db_path)
        await vault.initialize()
        items = await vault.search(query, limit=limit)
        if not items:
            console.print(f"[yellow]No results for '{query}'[/yellow]")
            return
        table = Table(title=f"Search: {query}")
        table.add_column("ID", style="dim", width=36)
        table.add_column("Title")
        table.add_column("Tags")
        for item in items:
            table.add_row(
                str(item.id),
                item.title,
                ", ".join(t.name for t in item.tags),
            )
        console.print(table)

    asyncio.run(_run())


@knowledge.command("list")
@click.option("--limit", "-l", default=20, help="Max items")
def knowledge_list(limit: int) -> None:
    """List knowledge items in the vault."""

    async def _run() -> None:
        config = get_config()
        vault = KnowledgeVault(config.vault_path, config.db_path)
        await vault.initialize()
        items = await vault.list_items(limit=limit)
        if not items:
            console.print("[yellow]Vault is empty.[/yellow]")
            return
        table = Table(title="Knowledge Vault")
        table.add_column("ID", style="dim", width=8)
        table.add_column("Title")
        table.add_column("Updated")
        for item in items:
            table.add_row(
                str(item.id)[:8],
                item.title,
                item.updated_at.strftime("%Y-%m-%d"),
            )
        console.print(table)

    asyncio.run(_run())


# ── Research commands ─────────────────────────────────────────────────────────

@cli.group()
def research() -> None:
    """Manage research sessions."""


@research.command("new")
@click.argument("title")
@click.option("--description", "-d", default=None)
def research_new(title: str, description: str | None) -> None:
    """Start a new research session."""

    async def _run() -> None:
        config = get_config()
        config.ensure_dirs()
        manager = ResearchSessionManager(config.db_path)
        await manager.initialize()
        session = await manager.create_session(title, description)
        console.print(
            f"[green]✓[/green] Session '[bold]{session.title}[/bold]' created\n"
            f"  ID: [dim]{session.id}[/dim]"
        )

    asyncio.run(_run())


@research.command("list")
def research_list() -> None:
    """List all research sessions."""

    async def _run() -> None:
        config = get_config()
        manager = ResearchSessionManager(config.db_path)
        await manager.initialize()
        sessions = await manager.list_sessions()
        if not sessions:
            console.print("[yellow]No research sessions found.[/yellow]")
            return
        table = Table(title="Research Sessions")
        table.add_column("ID", style="dim", width=8)
        table.add_column("Title")
        table.add_column("Status")
        table.add_column("Sources", justify="right")
        for s in sessions:
            table.add_row(
                str(s.id)[:8],
                s.title,
                s.status.value,
                str(len(s.sources)),
            )
        console.print(table)

    asyncio.run(_run())


@research.command("report")
@click.argument("session_id")
@click.option("--output", "-o", default=None, type=click.Path())
def research_report(session_id: str, output: str | None) -> None:
    """Generate a Markdown report for a research session."""

    async def _run() -> None:
        from uuid import UUID

        config = get_config()
        manager = ResearchSessionManager(config.db_path)
        await manager.initialize()
        session = await manager.get_session(UUID(session_id))
        if not session:
            console.print(f"[red]Session '{session_id}' not found.[/red]")
            return
        reporter = ReportGenerator()
        report = reporter.generate(session)
        if output:
            Path(output).write_text(report, encoding="utf-8")
            console.print(f"[green]✓[/green] Report saved to '{output}'")
        else:
            console.print(report)

    asyncio.run(_run())


if __name__ == "__main__":
    cli()
