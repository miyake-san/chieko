# Security & Execution Policy (`security-specialist`)

This document audits every script shipped under `scripts/`, detailing its behavior, filesystem and network footprint, external dependencies, and required threat boundaries.

## Script Inventory & Footprints

| Script | Runtime & Dependencies | Filesystem Footprint | Network Footprint | Subprocess Calls |
|---|---|---|---|---|
| `scripts/scan_db.py` | Python 3 stdlib only (`argparse`, `json`, `sqlite3`, `uuid`, `datetime`, `pathlib`) | Creates/reads/writes `<repo>/.security/scan.db` | None (offline) | None |
| `scripts/rank_files.py` | Python 3 stdlib only (`argparse`, `json`, `subprocess`, `pathlib`) | Reads target repo directory tree; writes ranked JSON to `--out` | None (offline) | `from-diff` invokes `git diff --name-only <base> <head>` with `shell=False` |
| `scripts/finalize.py` | Python 3 stdlib only (`argparse`, `hashlib`, `json`, `sqlite3`, `datetime`, `pathlib`) | Reads/updates `<scan-dir>/scan.db`; writes `findings.json`, `report.md`, `integrity.sha256` inside `--scan-dir` | None (offline) | None |
| `scripts/validate-findings.cjs` | Node.js stdlib only (`fs`, `path`), zero npm dependencies | Read-only: reads `references/report-schema.json` and the `<findings.json>` argument | None (offline) | None |
| `scripts/pentest.py` | Python 3 stdlib + optional pre-installed system binaries / Python packages (see below) | Read-only on system wordlists (`/usr/share/wordlists/...`, `/usr/share/seclists/...`, `/opt/wordlists/...`); optionally writes JSON to `--out` | **Active and passive network requests** (except `check-tools`, which is offline/read-only) | Invokes optional pre-installed CLI tools with explicit argument lists (`shell=False`) and timeouts (60–300s) |

## `scripts/pentest.py` Detailed Breakdown

`scripts/pentest.py` never downloads, installs, or executes remote code. It detects pre-installed tools (`shutil.which` / `__import__`) and falls back to Python standard library implementations:

- **`check-tools`** (offline, read-only): Checks local availability of optional binaries/packages and prints status. Never installs anything.
- **`recon-passive`**:
  - DNS: `dnspython` (optional) → `dig` (optional) → `socket.getaddrinfo` (stdlib).
  - WHOIS: `python-whois` (optional) → `whois` (optional) → none.
  - Subdomains: `subfinder` (optional) → `bbot` (optional) → HTTPS `GET` to `https://crt.sh/?q=%.<domain>&output=json` (15s timeout).
- **`recon-active`**:
  - Port scan: `nmap` (optional, 300s timeout) → `python3-nmap` / `python-nmap` (optional) → stdlib TCP `socket.connect_ex` scan (top 1024 or 1–65535 ports, 0.5s socket timeout).
- **`enumerate-web`**:
  - Directory probing: `gobuster` / `feroxbuster` / `dirsearch` (optional, 180s timeout) → stdlib `urllib` `HEAD` requests against 39 common paths (5s timeout each).
  - Tech detection: `whatweb` / `webtech` (optional) → stdlib `urllib` `GET` inspecting response headers (10s timeout).
- **`vuln-scan`**:
  - Web: `nikto` / `wapiti` / `nuclei` (optional, 300s timeout) → stdlib `urllib` `GET` checking 7 HTTP security headers.
  - Infra: delegates to `_port_scan` (top 1000).

## Threat Boundaries & Guardrails

1. **Authorization Gate (Mandatory for Network Probing):**
   - `localhost`, `127.0.0.1`, `0.0.0.0`, `*.local`, and RFC 1918 private ranges (`10.*`, `172.16–31.*`, `192.168.*`) may be tested without extra confirmation when owned by the user.
   - **Any external or production target** requires explicit written authorization and interactive user confirmation before running `pentest.py` (`recon-active`, `enumerate-web`, `vuln-scan`, or active DAST).
2. **No Silent Downloads or Installs:**
   - None of the scripts execute `curl | sh`, `git pull`, or `pip install`. Optional tool hints printed by `pentest.py check-tools` are informational only; users must install any third-party binaries or Python packages explicitly.
3. **Safe Subprocess Handling:**
   - Every `subprocess.run` call in `scripts/rank_files.py` and `scripts/pentest.py` uses argument lists (`shell=False`) and explicit timeouts on network tools.
4. **Secrets & Evidence Hygiene:**
   - Never embed live API keys, session cookies, passwords, or private tokens in `findings.json`, `report.md`, or `security-report.html` — redact credential values while preserving enough structure to prove impact.
   - Do not commit `.security/scan.db` or unredacted exploit evidence to public repositories.
5. **External Issue Trackers:**
   - Exporting findings via `steering/tracking.md` (`gh`, Jira API, Linear CLI) modifies external systems and must always receive explicit user approval before execution.
