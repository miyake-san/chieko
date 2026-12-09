"""Basic rule-based entity extractor for knowledge graph population."""

from __future__ import annotations

import re

from chieko_core.models import Entity


class EntityExtractor:
    """Simple rule-based entity extractor.

    For production use, replace with an NLP-based extractor
    (spaCy, transformers, or LLM-powered extraction).
    """

    # Patterns for common entity types
    PATTERNS: dict[str, re.Pattern] = {
        "URL": re.compile(r"https?://[^\s]+"),
        "EMAIL": re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Z|a-z]{2,}\b"),
        "ACRONYM": re.compile(r"\b[A-Z]{2,}\b"),
        "VERSION": re.compile(r"\bv?\d+\.\d+(?:\.\d+)?\b"),
    }

    def extract(self, text: str) -> list[Entity]:
        """Extract entities from text using regex patterns."""
        entities: list[Entity] = []
        seen: set[str] = set()

        for entity_type, pattern in self.PATTERNS.items():
            for match in pattern.finditer(text):
                value = match.group(0)
                if value not in seen:
                    seen.add(value)
                    entities.append(
                        Entity(
                            name=value,
                            entity_type=entity_type,
                        )
                    )
        return entities
