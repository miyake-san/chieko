"""NetworkX-based knowledge graph implementation."""

from __future__ import annotations

import json
from pathlib import Path
from uuid import UUID

import networkx as nx

from chieko_core.interfaces import KnowledgeGraphInterface
from chieko_core.models import Entity, Relationship


class NetworkXGraph(KnowledgeGraphInterface):
    """In-memory knowledge graph backed by NetworkX with JSON persistence."""

    def __init__(self, persist_path: Path | None = None) -> None:
        self.graph: nx.DiGraph = nx.DiGraph()
        self.persist_path = persist_path
        self._entities: dict[str, Entity] = {}

    async def add_entity(self, entity: Entity) -> Entity:
        """Add an entity node to the graph."""
        key = str(entity.id)
        self._entities[key] = entity
        self.graph.add_node(
            key,
            name=entity.name,
            entity_type=entity.entity_type,
            description=entity.description,
        )
        return entity

    async def add_relationship(self, relationship: Relationship) -> Relationship:
        """Add a directed edge between two entity nodes."""
        self.graph.add_edge(
            str(relationship.source_entity_id),
            str(relationship.target_entity_id),
            id=str(relationship.id),
            relationship_type=relationship.relationship_type,
            weight=relationship.weight,
            evidence=relationship.evidence,
        )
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

    def save(self) -> None:
        """Persist the graph to JSON."""
        if not self.persist_path:
            return
        data = {
            "entities": {
                k: v.model_dump(mode="json") for k, v in self._entities.items()
            },
            "edges": [
                {
                    "source": str(u),
                    "target": str(v),
                    **dict(attrs),
                }
                for u, v, attrs in self.graph.edges(data=True)
            ],
        }
        self.persist_path.parent.mkdir(parents=True, exist_ok=True)
        self.persist_path.write_text(json.dumps(data, indent=2), encoding="utf-8")

    def load(self) -> None:
        """Load the graph from JSON."""
        if not self.persist_path or not self.persist_path.exists():
            return
        data = json.loads(self.persist_path.read_text(encoding="utf-8"))
        for k, entity_data in data.get("entities", {}).items():
            entity = Entity(**entity_data)
            self._entities[k] = entity
            self.graph.add_node(k, **entity.model_dump(mode="json"))
        for edge in data.get("edges", []):
            source = edge.pop("source")
            target = edge.pop("target")
            self.graph.add_edge(source, target, **edge)
