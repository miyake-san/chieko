"""Tests for the SSRF/size guard (RE-7/RE-8) in the research collector."""

from __future__ import annotations

import ipaddress
from collections.abc import Iterable
from typing import Any

import httpx
import pytest
from chieko_research_engine import collector as collector_module
from chieko_research_engine.collector import SourceCollector
from chieko_research_engine.web_guard import (
    ALLOW_PRIVATE_ENV,
    MAX_REDIRECTS,
    FetchGuardError,
    allow_private_hosts,
    is_forbidden_ip,
    validate_url,
)

PUBLIC_IP = "93.184.216.34"


def resolver_returning(*addresses: str) -> Any:
    def resolve(_host: str, _port: int | None) -> Iterable[str]:
        return list(addresses)

    return resolve


def public_resolver() -> Any:
    return resolver_returning(PUBLIC_IP)


class TestSchemeAndCredentials:
    @pytest.mark.parametrize(
        "url",
        [
            "ftp://example.com/a",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "gopher://example.com/",
            "data:text/html,<b>x</b>",
        ],
    )
    def test_non_http_schemes_are_refused(self, url: str) -> None:
        with pytest.raises(FetchGuardError):
            validate_url(url, resolver=public_resolver())

    def test_credentials_are_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("https://user:pass@example.com/a", resolver=public_resolver())

    def test_empty_url_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("   ", resolver=public_resolver())

    def test_whitespace_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("http://example.com/a b", resolver=public_resolver())

    def test_missing_host_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("http:///path", resolver=public_resolver())

    def test_invalid_port_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("http://example.com:99999/a", resolver=public_resolver())

    def test_public_https_is_allowed(self) -> None:
        url = "https://example.com/article"
        assert validate_url(url, resolver=public_resolver()) == url


class TestForbiddenAddresses:
    @pytest.mark.parametrize(
        "address",
        [
            "127.0.0.1",
            "127.1.2.3",
            "0.0.0.0",
            "10.0.0.5",
            "172.16.0.1",
            "192.168.1.10",
            "169.254.169.254",
            "100.64.0.1",
            "224.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "2002:7f00:1::1",
        ],
    )
    def test_forbidden(self, address: str) -> None:
        assert is_forbidden_ip(ipaddress.ip_address(address)) is True

    @pytest.mark.parametrize("address", ["93.184.216.34", "2606:2800:220:1::1"])
    def test_public(self, address: str) -> None:
        assert is_forbidden_ip(ipaddress.ip_address(address)) is False


class TestHostResolution:
    @pytest.mark.parametrize(
        "url",
        [
            "http://127.0.0.1/admin",
            "http://[::1]/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.5:8080/",
        ],
    )
    def test_literal_private_addresses_are_refused(self, url: str) -> None:
        with pytest.raises(FetchGuardError):
            validate_url(url)

    def test_host_resolving_to_private_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url(
                "http://internal.example/", resolver=resolver_returning("10.0.0.5")
            )

    def test_any_private_answer_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url(
                "http://mixed.example/",
                resolver=resolver_returning(PUBLIC_IP, "127.0.0.1"),
            )

    def test_unresolvable_host_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("http://nothing.example/", resolver=resolver_returning())

    def test_embedded_ipv4_in_ipv6_is_refused(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url(
                "http://[::ffff:10.0.0.5]/", resolver=resolver_returning("::ffff:10.0.0.5")
            )


class TestOptOut:
    def test_env_flag_parsing(self) -> None:
        assert allow_private_hosts({ALLOW_PRIVATE_ENV: "1"}) is True
        assert allow_private_hosts({ALLOW_PRIVATE_ENV: "true"}) is True
        assert allow_private_hosts({ALLOW_PRIVATE_ENV: "0"}) is False
        assert allow_private_hosts({}) is False

    def test_allow_private_bypasses_ip_check(self) -> None:
        assert (
            validate_url("http://127.0.0.1:8000/x", allow_private=True)
            == "http://127.0.0.1:8000/x"
        )

    def test_allow_private_still_checks_scheme(self) -> None:
        with pytest.raises(FetchGuardError):
            validate_url("file:///etc/passwd", allow_private=True)


def html_response(
    body: str = "<html><head><title>T</title></head><body><main><p>ok</p></main></body></html>",
    content_type: str = "text/html; charset=utf-8",
) -> httpx.Response:
    return httpx.Response(200, headers={"content-type": content_type}, content=body.encode())


class TestCollectorTransport:
    async def test_happy_path_parses_html(self) -> None:
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(lambda request: html_response()),
        )
        source = await collector.fetch_url("http://example.com/article")
        assert source.source_type == "web"
        assert source.title == "T"
        assert source.raw_content == "ok"

    async def test_non_html_is_a_document(self) -> None:
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(
                lambda request: httpx.Response(
                    200,
                    headers={"content-type": "application/json"},
                    content=b'{"a": 1}',
                )
            ),
        )
        source = await collector.fetch_url("http://example.com/data.json")
        assert source.source_type == "document"
        assert source.raw_content == '{"a": 1}'
        assert source.title == "data.json"

    async def test_redirect_to_loopback_is_refused(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(302, headers={"location": "http://127.0.0.1:6379/"})

        collector = SourceCollector(
            resolver=public_resolver(), transport=httpx.MockTransport(handler)
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/a")

    async def test_redirect_to_metadata_is_refused(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(
                301, headers={"location": "http://169.254.169.254/latest/meta-data/"}
            )

        collector = SourceCollector(
            resolver=public_resolver(), transport=httpx.MockTransport(handler)
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/a")

    async def test_redirect_to_private_hostname_is_refused(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(307, headers={"location": "http://internal.example/"})

        def resolver(host: str, port: int | None) -> Iterable[str]:
            if host == "internal.example":
                return ["10.0.0.5"]
            return [PUBLIC_IP]

        collector = SourceCollector(
            resolver=resolver, transport=httpx.MockTransport(handler)
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/a")

    async def test_allowed_redirect_is_followed(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            if request.url.path == "/old":
                return httpx.Response(302, headers={"location": "/new"})
            return html_response()

        collector = SourceCollector(
            resolver=public_resolver(), transport=httpx.MockTransport(handler)
        )
        source = await collector.fetch_url("http://example.com/old")
        assert source.raw_content == "ok"
        # Oracle behaviour: the Source keeps the requested URL, not the final hop.
        assert source.url == "http://example.com/old"

    async def test_redirect_without_location_is_refused(self) -> None:
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(lambda request: httpx.Response(302)),
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/a")

    async def test_too_many_redirects_is_refused(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(302, headers={"location": "/again"})

        collector = SourceCollector(
            resolver=public_resolver(), transport=httpx.MockTransport(handler)
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/a")

    async def test_first_hop_is_validated(self) -> None:
        collector = SourceCollector(
            resolver=public_resolver(), transport=httpx.MockTransport(lambda r: html_response())
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://127.0.0.1/secret")

    async def test_body_over_cap_is_refused(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setattr(collector_module, "MAX_RESPONSE_BYTES", 64)
        body = "<html><body><main>" + ("x" * 200) + "</main></body></html>"
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(lambda request: html_response(body)),
        )
        with pytest.raises(FetchGuardError):
            await collector.fetch_url("http://example.com/big")

    async def test_body_exactly_at_cap_is_accepted(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        payload = "<html><body><main>" + ("y" * 20) + "</main></body></html>"
        monkeypatch.setattr(collector_module, "MAX_RESPONSE_BYTES", len(payload))
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(lambda request: html_response(payload)),
        )
        source = await collector.fetch_url("http://example.com/edge")
        assert source.raw_content == "y" * 20

    async def test_http_error_status_propagates(self) -> None:
        collector = SourceCollector(
            resolver=public_resolver(),
            transport=httpx.MockTransport(
                lambda request: httpx.Response(
                    404, headers={"content-type": "text/plain"}, content=b"nope"
                )
            ),
        )
        with pytest.raises(httpx.HTTPStatusError):
            await collector.fetch_url("http://example.com/missing")

    def test_redirect_limit_is_documented(self) -> None:
        assert MAX_REDIRECTS >= 1
