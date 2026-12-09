"""Source collection workflow for research sessions."""

from __future__ import annotations

from datetime import UTC, datetime
from urllib.parse import urljoin, urlparse

import httpx
from bs4 import BeautifulSoup
from chieko_core.models import Source

from chieko_research_engine.web_guard import (
    MAX_REDIRECTS,
    MAX_RESPONSE_BYTES,
    FetchGuardError,
    Resolver,
    allow_private_hosts,
    validate_url,
)


class SourceCollector:
    """Collects and processes web sources for research sessions."""

    def __init__(
        self,
        timeout: float = 30.0,
        *,
        resolver: Resolver | None = None,
        transport: httpx.AsyncBaseTransport | None = None,
    ) -> None:
        self.timeout = timeout
        self._resolver = resolver
        self._transport = transport

    async def fetch_url(self, url: str) -> Source:
        """Fetch a URL and extract its content as a Source.

        RE-7/RE-8 (ADR-013 R2): every hop is validated against the SSRF policy and
        the body is read in streaming with a hard byte cap.
        """
        allow_private = allow_private_hosts()
        validate_url(url, allow_private=allow_private, resolver=self._resolver)

        async with httpx.AsyncClient(
            timeout=self.timeout,
            follow_redirects=False,
            trust_env=False,
            transport=self._transport,
            headers={"User-Agent": "Chieko-Research-Bot/0.1"},
        ) as client:
            response, body = await self._get_with_guarded_redirects(
                client, url, allow_private=allow_private
            )
            content_type = response.headers.get("content-type", "")
            charset = response.charset_encoding or "utf-8"

        text = body.decode(charset, errors="replace")
        if "text/html" in content_type:
            return self._parse_html(url, text)
        return Source(
            title=urlparse(url).path.split("/")[-1] or url,
            url=url,
            raw_content=text,
            source_type="document",
            accessed_at=datetime.now(UTC),
        )

    async def _get_with_guarded_redirects(
        self,
        client: httpx.AsyncClient,
        url: str,
        *,
        allow_private: bool,
    ) -> tuple[httpx.Response, bytes]:
        """One GET at a time, revalidating each redirect hop (RE-7)."""
        current = url
        for _hop in range(MAX_REDIRECTS + 1):
            validate_url(current, allow_private=allow_private, resolver=self._resolver)
            async with client.stream("GET", current) as response:
                if response.is_redirect:
                    location = response.headers.get("location")
                    if not location:
                        raise FetchGuardError(
                            f"Redirect from '{current}' has no Location header."
                        )
                    current = urljoin(str(response.url), location)
                    continue
                response.raise_for_status()
                body = await _read_capped(response, MAX_RESPONSE_BYTES)
                return response, body
        raise FetchGuardError(
            f"Too many redirects (limit {MAX_REDIRECTS}) while fetching '{url}'."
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


async def _read_capped(response: httpx.Response, limit: int) -> bytes:
    """Read the body in streaming, aborting as soon as ``limit`` is exceeded."""
    chunks: list[bytes] = []
    total = 0
    async for chunk in response.aiter_bytes():
        total += len(chunk)
        if total > limit:
            raise FetchGuardError(
                f"Response body exceeds the {limit} byte limit."
            )
        chunks.append(chunk)
    return b"".join(chunks)
