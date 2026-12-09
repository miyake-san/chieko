"""Entry point for the Chieko web server.

WEB-1 (ADR-013 R3): the API used to bind ``0.0.0.0:8080`` with no authentication at
all, exposing every mutating ``POST``/``DELETE`` endpoint on the network. It now
binds loopback by default, requires an explicit bearer token whenever
``CHIEKO_WEB_HOST`` is **not** loopback, and compares that token in constant time.
"""

from __future__ import annotations

import hmac
import ipaddress
import os
from collections.abc import Awaitable, Callable, Mapping

import uvicorn
from fastapi import FastAPI
from starlette.requests import Request
from starlette.responses import JSONResponse, Response

from chieko_web.app import create_app

DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 8080
HOST_ENV = "CHIEKO_WEB_HOST"
PORT_ENV = "CHIEKO_WEB_PORT"
TOKEN_ENV = "CHIEKO_WEB_TOKEN"

_LOOPBACK_NAMES = frozenset({"localhost", "localhost.localdomain", "ip6-localhost"})


def is_loopback_host(host: str) -> bool:
    """Return True when ``host`` only accepts local connections."""
    value = host.strip().strip("[]").lower()
    if "%" in value:  # IPv6 zone id, e.g. fe80::1%lo0
        value = value.split("%", 1)[0]
    if value in _LOOPBACK_NAMES:
        return True
    try:
        return ipaddress.ip_address(value).is_loopback
    except ValueError:
        return False


def resolve_bind(environ: Mapping[str, str]) -> tuple[str, int, str | None]:
    """Compute ``(host, port, token)`` from the environment, or refuse to start.

    A non-loopback bind without ``CHIEKO_WEB_TOKEN`` raises ``SystemExit`` so the
    process never exposes an unauthenticated API.
    """
    host = (environ.get(HOST_ENV) or "").strip() or DEFAULT_HOST

    raw_port = (environ.get(PORT_ENV) or "").strip()
    port = DEFAULT_PORT
    if raw_port:
        try:
            port = int(raw_port)
        except ValueError as exc:
            raise SystemExit(
                f"{PORT_ENV} must be an integer, got {raw_port!r}."
            ) from exc
        if not 1 <= port <= 65535:
            raise SystemExit(f"{PORT_ENV} must be between 1 and 65535, got {port}.")

    token = (environ.get(TOKEN_ENV) or "").strip() or None

    if not is_loopback_host(host):
        if token is None:
            raise SystemExit(
                f"Refusing to start: {HOST_ENV}={host!r} is not a loopback address. "
                f"Set {TOKEN_ENV} to require a bearer token, or bind 127.0.0.1."
            )
        if len(token) < 16:
            raise SystemExit(
                f"{TOKEN_ENV} is too short ({len(token)} chars); use at least 16."
            )

    return host, port, token


def with_bearer_token(app: FastAPI, token: str) -> FastAPI:
    """Require ``Authorization: Bearer <token>`` on every route (WEB-1)."""
    expected = token.encode("utf-8")

    async def guard(
        request: Request, call_next: Callable[[Request], Awaitable[Response]]
    ) -> Response:
        header = request.headers.get("authorization", "")
        scheme, _, credential = header.partition(" ")
        given = credential.strip().encode("utf-8")
        if scheme.lower() != "bearer" or not hmac.compare_digest(given, expected):
            return JSONResponse(
                {"detail": "Unauthorized"},
                status_code=401,
                headers={"WWW-Authenticate": "Bearer"},
            )
        return await call_next(request)

    app.middleware("http")(guard)
    return app


def main() -> None:
    """Run the Chieko web server."""
    host, port, token = resolve_bind(os.environ)
    app = create_app()
    if token is not None:
        app = with_bearer_token(app, token)
    uvicorn.run(app, host=host, port=port)


if __name__ == "__main__":
    main()
