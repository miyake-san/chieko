"""Source collection workflow for research sessions."""

from __future__ import annotations

from datetime import UTC, datetime
from urllib.parse import urlparse

import httpx
from bs4 import BeautifulSoup

from chieko_core.models import Source


class SourceCollector:
    """Collects and processes web sources for research sessions."""

    def __init__(self, timeout: float = 30.0) -> None:
        self.timeout = timeout

    async def fetch_url(self, url: str) -> Source:
        """Fetch a URL and extract its content as a Source."""
        async with httpx.AsyncClient(
            timeout=self.timeout,
            follow_redirects=True,
            headers={"User-Agent": "Chieko-Research-Bot/0.1"},
        ) as client:
            response = await client.get(url)
            response.raise_for_status()
            content_type = response.headers.get("content-type", "")

            if "text/html" in content_type:
                return self._parse_html(url, response.text)
            else:
                return Source(
                    title=urlparse(url).path.split("/")[-1] or url,
                    url=url,
                    raw_content=response.text,
                    source_type="document",
                    accessed_at=datetime.now(UTC),
                )

    def _parse_html(self, url: str, html: str) -> Source:
        """Parse HTML and extract meaningful content."""
        soup = BeautifulSoup(html, "html.parser")

        title_tag = soup.find("title")
        title = title_tag.get_text(strip=True) if title_tag else urlparse(url).netloc

        # Remove script/style
        for tag in soup(["script", "style", "nav", "footer", "header"]):
            tag.decompose()

        # Extract main content
        main = soup.find("main") or soup.find("article") or soup.find("body")
        raw_content = main.get_text(separator="\n", strip=True) if main else ""

        # Author / date meta
        author = None
        author_meta = soup.find("meta", attrs={"name": "author"})
        if author_meta and isinstance(author_meta, object):
            author = author_meta.get("content")  # type: ignore[union-attr]

        return Source(
            title=title,
            url=url,
            author=author,
            raw_content=raw_content,
            source_type="web",
            accessed_at=datetime.now(UTC),
            metadata={"domain": urlparse(url).netloc},
        )

    def create_manual_source(
        self,
        title: str,
        content: str,
        url: str | None = None,
        author: str | None = None,
        source_type: str = "manual",
    ) -> Source:
        """Create a manually-entered source."""
        return Source(
            title=title,
            url=url,
            author=author,
            raw_content=content,
            source_type=source_type,
            accessed_at=datetime.now(UTC),
        )
