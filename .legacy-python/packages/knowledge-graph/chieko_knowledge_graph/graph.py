"""NetworkX-based knowledge graph implementation."""

from __future__ import annotations

import json
from uuid import UUID

import networkx as nx

from chieko_core.interfaces import KnowledgeGraphInterface
from chieko_core.models import Entity, Relationship
from chieko_knowledge_base.database import KnowledgeDatabase


class NetworkXGraph(KnowledgeGraphInterface):
    """In-memory knowledge graph backed by NetworkX.

    Per ADR-003 (graph-as-a-view over the relational store), entities and
    relationships are persisted as tables in the shared
    :class:`~chieko_knowledge_base.database.KnowledgeDatabase` rather than a
    standalone graph-specific database. NetworkX is used only as an
    in-process algorithm cache: writes go straight to the database, and
    ``load`` rebuilds the in-memory graph from it on demand (e.g. at
    startup, or after external changes).
    """

    def __init__(self, database: KnowledgeDatabase) -> None:
        self.database = database
        self.graph: nx.DiGraph = nx.DiGraph()
        self._entities: dict[str, Entity] = {}

    def _index_entity(self, entity: Entity) -> None:
        """Add an entity to the in-memory cache and graph."""
        key = str(entity.id)
        self._entities[key] = entity
        self.graph.add_node(
            key,
            name=entity.name,
            entity_type=entity.entity_type,
            description=entity.description,
        )

    def _index_edge(self, relationship: Relationship) -> None:
        """Add a relationship to the in-memory graph."""
        self.graph.add_edge(
            str(relationship.source_entity_id),
            str(relationship.target_entity_id),
            id=str(relationship.id),
            relationship_type=relationship.relationship_type,
            weight=relationship.weight,
            evidence=relationship.evidence,
        )

    async def add_entity(self, entity: Entity) -> Entity:
        """Persist an entity to the database and index it in the graph."""
        await self.database.upsert_entity(entity)
        self._index_entity(entity)
        return entity

    async def add_relationship(self, relationship: Relationship) -> Relationship:
        """Persist a relationship to the database and index it in the graph."""
        await self.database.add_edge(relationship)
        self._index_edge(relationship)
        return relationship

    async def get_neighbors(
        self, entity_id: UUID, max_depth: int = 1
    ) -> list[Entity]:
        """Return neighbor entities up to max_depth hops away."""
        key = str(entity_id)
        if key not in self.graph:
            return []
        nodes: set[str] = set()
        frontier = {key}
        for _ in range(max_depth):
            next_frontier: set[str] = set()
            for node in frontier:
                successors = set(self.graph.successors(node))
                predecessors = set(self.graph.predecessors(node))
                next_frontier |= (successors | predecessors) - nodes - {key}
            nodes |= next_frontier
            frontier = next_frontier

        return [
            self._entities[n]
            for n in nodes
            if n in self._entities
        ]

    async def extract_entities(self, text: str) -> list[Entity]:
        """Basic rule-based entity extraction (override with NLP for production)."""
        from chieko_knowledge_graph.extractor import EntityExtractor
        extractor = EntityExtractor()
        return extractor.extract(text)

    async def find_path(
        self, source_id: UUID, target_id: UUID
    ) -> list[Entity]:
        """Find shortest path between two entities."""
        try:
            path_keys = nx.shortest_path(
                self.graph, str(source_id), str(target_id)
            )
            return [
                self._entities[k] for k in path_keys if k in self._entities
            ]
        except nx.NetworkXNoPath:
            return []
        except nx.NodeNotFound:
            return []

    async def load(self) -> None:
        """Rebuild the in-memory graph cache from the database."""
        self.graph = nx.DiGraph()
        self._entities = {}
        for row in await self.database.list_entity_rows():
            entity = Entity(
                id=row["id"],
                name=row["name"],
                entity_type=row["entity_type"],
                description=row["description"],
                properties=json.loads(row["properties_json"]),
                source_ids=json.loads(row["source_ids_json"]),
            )
            self._index_entity(entity)
        for row in await self.database.list_edge_rows():
            relationship = Relationship(
                id=row["id"],
                source_entity_id=row["source_id"],
                target_entity_id=row["target_id"],
                relationship_type=row["relationship_type"],
                weight=row["weight"],
                properties=json.loads(row["properties_json"]),
                evidence=row["evidence"],
            )
            self._index_edge(relationship)

