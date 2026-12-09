"""SSRF and size guards for outbound HTTP fetching (RE-7/RE-8, ADR-013 R2).

The legacy collector fetched any URL, followed any redirect and buffered the
whole body, so an agent (or a prompt injection) could reach loopback services,
RFC1918 hosts and cloud metadata endpoints, or exhaust memory.

The policy implemented here:

* scheme must be ``http`` or ``https``;
* credentials in the URL (``user:pass@``) are refused;
* the host is resolved once and **every** resulting address must be public
  (private, loopback, link-local, multicast, reserved, unspecified — including
  an IPv4 address embedded in IPv6 — are refused);
* every redirect hop is validated again; the chain is capped;
* the body is read in streaming and capped;
* proxies from the environment are ignored (``trust_env=False``).

Explicit opt-out for deliberate local use (same convention as the Rust port,
D-re-1): ``CHIEKO_ALLOW_PRIVATE_HOSTS=1``.

Known limit: the address is validated *before* the connection is opened, so a
DNS-rebinding attacker can in principle answer differently on the second
resolution. Python's ``httpx`` offers no hook to pin the validated address, so
the residual risk is documented instead of silently ignored (ADR-013).
"""

from __future__ import annotations

import ipaddress
import os
import socket
from collections.abc import Callable, Iterable, Mapping
from urllib.parse import urlsplit

__all__ = [
    "ALLOW_PRIVATE_ENV",
    "ALLOWED_SCHEMES",
    "MAX_REDIRECTS",
    "MAX_RESPONSE_BYTES",
    "FetchGuardError",
    "allow_private_hosts",
    "is_forbidden_ip",
    "resolve_host_addresses",
    "validate_url",
]

ALLOW_PRIVATE_ENV = "CHIEKO_ALLOW_PRIVATE_HOSTS"
ALLOWED_SCHEMES = frozenset({"http", "https"})
MAX_RESPONSE_BYTES = 5 * 1024 * 1024
MAX_REDIRECTS = 5

Resolver = Callable[[str, int | None], Iterable[str]]

_TRUTHY = frozenset({"1", "true", "yes", "on"})


class FetchGuardError(ValueError):
    """Raised when a URL or a response violates the fetch policy."""


def allow_private_hosts(environ: Mapping[str, str] | None = None) -> bool:
    """Whether loopback/private targets are allowed (opt-in, RE-7 D-re-1)."""
    source = os.environ if environ is None else environ
    return str(source.get(ALLOW_PRIVATE_ENV, "")).strip().lower() in _TRUTHY


def is_forbidden_ip(address: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    """True for addresses that must never be fetched by default."""
    if isinstance(address, ipaddress.IPv6Address):
        mapped = address.ipv4_mapped
        if mapped is not None:
            return is_forbidden_ip(mapped)
        six_to_four = address.sixtofour
        if six_to_four is not None:
            return is_forbidden_ip(six_to_four)
        if address.teredo is not None:
            return True  # conservative: Teredo tunnels are never needed here
    # ``not is_global`` is the catch-all: from 3.13 on it also covers shared
    # address space (100.64/10), IETF protocol assignments and other ranges that
    # ``is_private`` no longer reports. The explicit checks keep the intent
    # readable and independent of ``ipaddress`` refactors.
    return (
        address.is_private
        or address.is_loopback
        or address.is_link_local
        or address.is_multicast
        or address.is_reserved
        or address.is_unspecified
        or not address.is_global
    )


def default_resolver(host: str, port: int | None) -> list[str]:
    """Resolve ``host`` with the system resolver (test seam for the callers)."""
    infos = socket.getaddrinfo(host, port or 80, proto=socket.IPPROTO_TCP)
    addresses: list[str] = []
    for info in infos:
        address = str(info[4][0])
        if address not in addresses:
            addresses.append(address)
    return addresses


def resolve_host_addresses(
    host: str, port: int | None, resolver: Resolver | None = None
) -> list[str]:
    """Return every address ``host`` resolves to, without filtering."""
    function = resolver or default_resolver
    return [str(address) for address in function(host, port)]


def validate_url(
    url: str,
    *,
    allow_private: bool = False,
    resolver: Resolver | None = None,
) -> str:
    """Validate one URL hop and return it unchanged.

    Raises:
        FetchGuardError: when the scheme, the credentials, the host or any
            resolved address is not acceptable.
    """
    if not isinstance(url, str) or not url.strip():
        raise FetchGuardError("URL must be a non-empty string.")
    if any(character in url for character in "\r\n\t "):
        raise FetchGuardError(f"URL '{url}' contains whitespace or control characters.")

    parts = urlsplit(url)
    scheme = parts.scheme.lower()
    if scheme not in ALLOWED_SCHEMES:
        raise FetchGuardError(
            f"URL scheme '{parts.scheme}' is not allowed; use http or https."
        )
    if parts.username is not None or parts.password is not None:
        raise FetchGuardError("URL must not contain credentials.")
    host = parts.hostname
    if not host:
        raise FetchGuardError(f"URL '{url}' has no host.")
    try:
        port = parts.port
    except ValueError as exc:
        raise FetchGuardError(f"URL '{url}' has an invalid port: {exc}") from exc

    if allow_private:
        return url

    try:
        literal = ipaddress.ip_address(host)
    except ValueError:
        literal = None

    if literal is not None:
        addresses: list[ipaddress.IPv4Address | ipaddress.IPv6Address] = [literal]
    else:
        raw = resolve_host_addresses(host, port, resolver)
        if not raw:
            raise FetchGuardError(f"Host '{host}' did not resolve to any address.")
        addresses = []
        for candidate in raw:
            try:
                addresses.append(ipaddress.ip_address(candidate.split("%", 1)[0]))
            except ValueError as exc:
                raise FetchGuardError(
                    f"Host '{host}' resolved to an unparseable address '{candidate}'."
                ) from exc

    for address in addresses:
        if is_forbidden_ip(address):
            raise FetchGuardError(
                f"Host '{host}' resolves to the non-public address {address}; "
                f"refusing to fetch it (set {ALLOW_PRIVATE_ENV}=1 for deliberate local use)."
            )
    return url
