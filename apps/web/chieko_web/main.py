"""Entry point for the Chieko web server."""

from __future__ import annotations

import uvicorn

from chieko_web.app import create_app


def main() -> None:
    """Run the Chieko web server."""
    app = create_app()
    uvicorn.run(app, host="0.0.0.0", port=8080)  # noqa: S104


if __name__ == "__main__":
    main()
