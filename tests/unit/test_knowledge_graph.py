"""Tests for the knowledge graph."""

from __future__ import annotations

from pathlib import Path

import pytest

from chieko_core.models import Entity, Relationship
from chieko_knowledge_base.database import KnowledgeDatabase
from chieko_knowledge_graph.graph import NetworkXGraph
from chieko_knowledge_graph.extractor import EntityExtractor


class TestNetworkXGraph:
    @pytest.fixture
    async def database(self, tmp_path: Path) -> KnowledgeDatabase:
        db = KnowledgeDatabase(tmp_path / "chieko.db")
        await db.initialize()
        return db

    @pytest.fixture
    async def graph(self, database: KnowledgeDatabase) -> NetworkXGraph:
        return NetworkXGraph(database)

    async def test_add_and_find_entity(self, graph: NetworkXGraph) -> None:
        entity = Entity(name="Python", entity_type="LANGUAGE")
        added = await graph.add_entity(entity)
        assert added.id == entity.id
        assert entity.id in [e.id for e in graph._entities.values()]

    async def test_add_entity_persists_to_database(
        self, graph: NetworkXGraph, database: KnowledgeDatabase
    ) -> None:
        entity = Entity(name="Python", entity_type="LANGUAGE")
        await graph.add_entity(entity)
        rows = await database.list_entity_rows()
        assert any(row["id"] == str(entity.id) for row in rows)

    async def test_add_relationship(self, graph: NetworkXGraph) -> None:
        e1 = Entity(name="Python", entity_type="LANGUAGE")
        e2 = Entity(name="FastAPI", entity_type="FRAMEWORK")
        await graph.add_entity(e1)
        await graph.add_entity(e2)

        rel = Relationship(
            source_entity_id=e1.id,
            target_entity_id=e2.id,
            relationship_type="USED_BY",
        )
        added = await graph.add_relationship(rel)
        assert graph.graph.has_edge(str(e1.id), str(e2.id))
        assert added.id == rel.id

    async def test_add_relationship_persists_to_database(
        self, graph: NetworkXGraph, database: KnowledgeDatabase
    ) -> None:
        e1 = Entity(name="Python", entity_type="LANGUAGE")
        e2 = Entity(name="FastAPI", entity_type="FRAMEWORK")
        await graph.add_entity(e1)
        await graph.add_entity(e2)
        rel = Relationship(
            source_entity_id=e1.id,
            target_entity_id=e2.id,
            relationship_type="USED_BY",
        )
        await graph.add_relationship(rel)
        rows = await database.list_edge_rows()
        assert any(row["id"] == str(rel.id) for row in rows)

    async def test_get_neighbors(self, graph: NetworkXGraph) -> None:
        center = Entity(name="Python", entity_type="LANGUAGE")
        neighbor1 = Entity(name="FastAPI", entity_type="FRAMEWORK")
        neighbor2 = Entity(name="SQLite", entity_type="DATABASE")
        await graph.add_entity(center)
        await graph.add_entity(neighbor1)
        await graph.add_entity(neighbor2)

        await graph.add_relationship(Relationship(
            source_entity_id=center.id,
            target_entity_id=neighbor1.id,
            relationship_type="ENABLES",
        ))
        await graph.add_relationship(Relationship(
            source_entity_id=center.id,
            target_entity_id=neighbor2.id,
            relationship_type="INTEGRATES",
        ))

        neighbors = await graph.get_neighbors(center.id)
        neighbor_names = [n.name for n in neighbors]
        assert "FastAPI" in neighbor_names
        assert "SQLite" in neighbor_names

    async def test_find_path(self, graph: NetworkXGraph) -> None:
        a = Entity(name="A", entity_type="NODE")
        b = Entity(name="B", entity_type="NODE")
        c = Entity(name="C", entity_type="NODE")
        for e in [a, b, c]:
            await graph.add_entity(e)
        await graph.add_relationship(Relationship(
            source_entity_id=a.id, target_entity_id=b.id, relationship_type="CONNECTS"
        ))
        await graph.add_relationship(Relationship(
            source_entity_id=b.id, target_entity_id=c.id, relationship_type="CONNECTS"
        ))

        path = await graph.find_path(a.id, c.id)
        assert len(path) >= 2

    async def test_load_rebuilds_graph_from_database(
        self, graph: NetworkXGraph, database: KnowledgeDatabase
    ) -> None:
        entity = Entity(name="Chieko", entity_type="PROJECT")
        await graph.add_entity(entity)

        # A second graph instance sharing the same database should be able
        # to rebuild its in-memory cache via `load()`, without a standalone
        # graph-specific file (ADR-003).
        new_graph = NetworkXGraph(database)
        assert new_graph._entities == {}
        await new_graph.load()
        assert any(e.name == "Chieko" for e in new_graph._entities.values())

    async def test_load_rebuilds_relationships_from_database(
        self, graph: NetworkXGraph, database: KnowledgeDatabase
    ) -> None:
        a = Entity(name="A", entity_type="NODE")
        b = Entity(name="B", entity_type="NODE")
        await graph.add_entity(a)
        await graph.add_entity(b)
        await graph.add_relationship(Relationship(
            source_entity_id=a.id, target_entity_id=b.id, relationship_type="CONNECTS"
        ))

        new_graph = NetworkXGraph(database)
        await new_graph.load()
        assert new_graph.graph.has_edge(str(a.id), str(b.id))


class TestEntityExtractor:
    def test_extract_urls(self) -> None:
        extractor = EntityExtractor()
        text = "Check https://example.com and https://docs.python.org for docs."
        entities = extractor.extract(text)
        urls = [e for e in entities if e.entity_type == "URL"]
        assert len(urls) >= 2

    def test_extract_acronyms(self) -> None:
        extractor = EntityExtractor()
        text = "The MCP protocol enables AI and LLM integration via API."
        entities = extractor.extract(text)
        acronyms = [e.name for e in entities if e.entity_type == "ACRONYM"]
        assert "MCP" in acronyms

    def test_extract_versions(self) -> None:
        extractor = EntityExtractor()
        text = "Using Python 3.13 and FastAPI v0.115.0 in this project."
        entities = extractor.extract(text)
        versions = [e.name for e in entities if e.entity_type == "VERSION"]
        assert len(versions) >= 1
