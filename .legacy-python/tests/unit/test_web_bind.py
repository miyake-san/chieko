"""Tests for WEB-1: loopback bind by default and token on non-loopback binds."""

from __future__ import annotations

from typing import Any

import pytest
from chieko_web.main import (
    DEFAULT_HOST,
    DEFAULT_PORT,
    TOKEN_ENV,
    is_loopback_host,
    main,
    resolve_bind,
    with_bearer_token,
)
from fastapi import FastAPI
from fastapi.testclient import TestClient


class TestIsLoopbackHost:
    @pytest.mark.parametrize(
        "host",
        ["127.0.0.1", "127.1.2.3", "::1", "[::1]", "localhost", "LOCALHOST", " 127.0.0.1 "],
    )
    def test_loopback(self, host: str) -> None:
        assert is_loopback_host(host) is True

    @pytest.mark.parametrize(
        "host",
        ["0.0.0.0", "::", "10.0.0.5", "192.168.1.10", "8.8.8.8", "example.com", ""],
    )
    def test_not_loopback(self, host: str) -> None:
        assert is_loopback_host(host) is False


class TestResolveBind:
    def test_defaults_to_loopback(self) -> None:
        host, port, token = resolve_bind({})
        assert host == DEFAULT_HOST == "127.0.0.1"
        assert port == DEFAULT_PORT == 8080
        assert token is None

    def test_host_and_port_from_env(self) -> None:
        host, port, token = resolve_bind(
            {"CHIEKO_WEB_HOST": "127.0.0.5", "CHIEKO_WEB_PORT": "9000"}
        )
        assert (host, port, token) == ("127.0.0.5", 9000, None)

    def test_non_loopback_without_token_refuses_to_start(self) -> None:
        with pytest.raises(SystemExit) as excinfo:
            resolve_bind({"CHIEKO_WEB_HOST": "0.0.0.0"})
        assert TOKEN_ENV in str(excinfo.value)

    def test_non_loopback_with_token(self) -> None:
        token = "s" * 24
        host, _port, actual = resolve_bind(
            {"CHIEKO_WEB_HOST": "0.0.0.0", TOKEN_ENV: token}
        )
        assert host == "0.0.0.0"
        assert actual == token

    def test_short_token_is_refused(self) -> None:
        with pytest.raises(SystemExit):
            resolve_bind({"CHIEKO_WEB_HOST": "10.1.1.1", TOKEN_ENV: "curto"})

    def test_invalid_port_is_refused(self) -> None:
        with pytest.raises(SystemExit):
            resolve_bind({"CHIEKO_WEB_PORT": "abc"})

    def test_out_of_range_port_is_refused(self) -> None:
        with pytest.raises(SystemExit):
            resolve_bind({"CHIEKO_WEB_PORT": "70000"})

    def test_loopback_ignores_token_requirement(self) -> None:
        _host, _port, token = resolve_bind({"CHIEKO_WEB_HOST": "127.0.0.1"})
        assert token is None


def _protected_app() -> FastAPI:
    app = FastAPI()

    @app.get("/health")
    def health() -> dict[str, str]:
        return {"status": "ok"}

    @app.post("/knowledge")
    def create() -> dict[str, str]:
        return {"ok": "created"}

    return with_bearer_token(app, "t" * 20)


class TestBearerMiddleware:
    def test_request_without_token_is_unauthorized(self) -> None:
        with TestClient(_protected_app()) as client:
            response = client.get("/health")
        assert response.status_code == 401
        assert response.headers["www-authenticate"] == "Bearer"

    def test_mutating_route_without_token_is_unauthorized(self) -> None:
        with TestClient(_protected_app()) as client:
            response = client.post("/knowledge")
        assert response.status_code == 401

    def test_wrong_token_is_unauthorized(self) -> None:
        with TestClient(_protected_app()) as client:
            response = client.get(
                "/health", headers={"Authorization": "Bearer wrong"}
            )
        assert response.status_code == 401

    def test_wrong_scheme_is_unauthorized(self) -> None:
        with TestClient(_protected_app()) as client:
            response = client.get(
                "/health", headers={"Authorization": f"Basic {'t' * 20}"}
            )
        assert response.status_code == 401

    def test_valid_token_passes(self) -> None:
        with TestClient(_protected_app()) as client:
            response = client.get(
                "/health", headers={"Authorization": f"Bearer {'t' * 20}"}
            )
        assert response.status_code == 200


class TestMainBind:
    def test_main_binds_loopback_by_default(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        calls: list[tuple[Any, str, int]] = []

        class FakeApp:
            def middleware(self, _kind: str) -> Any:  # pragma: no cover - unused
                raise AssertionError("middleware must not be installed on loopback")

        monkeypatch.delenv("CHIEKO_WEB_HOST", raising=False)
        monkeypatch.delenv(TOKEN_ENV, raising=False)
        monkeypatch.setattr("chieko_web.main.create_app", lambda: FakeApp())
        monkeypatch.setattr(
            "chieko_web.main.uvicorn.run",
            lambda app, host, port: calls.append((app, host, port)),
        )

        main()

        assert calls and calls[0][1] == "127.0.0.1"
        assert calls[0][2] == 8080

    def test_main_refuses_non_loopback_without_token(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("CHIEKO_WEB_HOST", "0.0.0.0")
        monkeypatch.delenv(TOKEN_ENV, raising=False)
        monkeypatch.setattr("chieko_web.main.create_app", lambda: FastAPI())
        monkeypatch.setattr(
            "chieko_web.main.uvicorn.run",
            lambda *_args, **_kwargs: pytest.fail("server must not start"),
        )

        with pytest.raises(SystemExit):
            main()

    def test_main_installs_token_guard_for_non_loopback(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        recorded: dict[str, Any] = {}

        def fake_run(app: Any, host: str, port: int) -> None:
            recorded["app"] = app
            recorded["host"] = host

        monkeypatch.setenv("CHIEKO_WEB_HOST", "0.0.0.0")
        monkeypatch.setenv(TOKEN_ENV, "z" * 20)
        monkeypatch.setattr("chieko_web.main.create_app", lambda: FastAPI())
        monkeypatch.setattr("chieko_web.main.uvicorn.run", fake_run)

        main()

        assert recorded["host"] == "0.0.0.0"
        with TestClient(recorded["app"]) as client:
            assert client.get("/health").status_code == 401
