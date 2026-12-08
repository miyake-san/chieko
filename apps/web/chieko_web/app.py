"""Chieko Web Application - FastAPI REST API."""

from __future__ import annotations

from contextlib import asynccontextmanager
from typing import AsyncGenerator
from uuid import UUID

from fastapi import FastAPI, HTTPException
from pydantic import BaseModel

from chieko_core.config import ChiekoConfig
from chieko_core.models import KnowledgeItem, Tag
from chieko_knowledge_base.vault import KnowledgeVault


# ── Request/Response Models ────────────────────────────────────────────────────

class AddKnowledgeRequest(BaseModel):
    title: str
    content: str
    summary: str | None = None
    tags: list[str] = []


class KnowledgeResponse(BaseModel):
    id: str
    title: str
    summary: str | None
    tags: list[str]
    created_at: str
    updated_at: str


# ── Application factory ────────────────────────────────────────────────────────

def create_app() -> FastAPI:
    """Create and configure the Chieko FastAPI application."""
    config = ChiekoConfig()

    @asynccontextmanager
    async def lifespan(app: FastAPI) -> AsyncGenerator[None, None]:
        config.ensure_dirs()
        vault: KnowledgeVault = app.state.vault
        await vault.initialize()
        yield

    app = FastAPI(
        title="Chieko API",
        description="Chieko (知恵庫) — AI-powered Research Operating System",
        version="0.1.0",
        lifespan=lifespan,
    )

    vault = KnowledgeVault(config.vault_path, config.db_path)
    app.state.vault = vault

    # ── Knowledge endpoints ────────────────────────────────────────────────

    @app.get("/health")
    async def health() -> dict:
        return {"status": "ok", "service": "chieko-api"}

    @app.post("/knowledge", response_model=KnowledgeResponse, status_code=201)
    async def add_knowledge(req: AddKnowledgeRequest) -> KnowledgeResponse:
        item = KnowledgeItem(
            title=req.title,
            content=req.content,
            summary=req.summary,
            tags=[Tag(name=t) for t in req.tags],
        )
        saved = await vault.add_item(item)
        return _to_response(saved)

    @app.get("/knowledge", response_model=list[KnowledgeResponse])
    async def list_knowledge(offset: int = 0, limit: int = 20) -> list[KnowledgeResponse]:
        items = await vault.list_items(offset=offset, limit=limit)
        return [_to_response(i) for i in items]

    @app.get("/knowledge/search", response_model=list[KnowledgeResponse])
    async def search_knowledge(q: str, limit: int = 10) -> list[KnowledgeResponse]:
        items = await vault.search(q, limit=limit)
        return [_to_response(i) for i in items]

    @app.get("/knowledge/{item_id}", response_model=KnowledgeResponse)
    async def get_knowledge(item_id: UUID) -> KnowledgeResponse:
        item = await vault.get_item(item_id)
        if not item:
            raise HTTPException(status_code=404, detail="Knowledge item not found")
        return _to_response(item)

    @app.delete("/knowledge/{item_id}", status_code=204)
    async def delete_knowledge(item_id: UUID) -> None:
        deleted = await vault.delete_item(item_id)
        if not deleted:
            raise HTTPException(status_code=404, detail="Knowledge item not found")

    return app


def _to_response(item: KnowledgeItem) -> KnowledgeResponse:
    return KnowledgeResponse(
        id=str(item.id),
        title=item.title,
        summary=item.summary,
        tags=[t.name for t in item.tags],
        created_at=item.created_at.isoformat(),
        updated_at=item.updated_at.isoformat(),
    )
