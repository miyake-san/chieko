# Upstream Provenance

- **Upstream Repository:** https://github.com/fabricioctelles/skills
- **Upstream Path:** `skills/security-specialist`
- **Pinned Commit SHA:** `f4721a68d4ac69393c84a37e1b291090771d8e52`
- **License:** Apache-2.0
- **Author & Credits:** Created by `ft.ia.br` (`@fabricioctelles`). The v2.0 6-phase parallel-agent audit pipeline (Recon → Hunt → Adversarial Validate → Report → Schema → Independent Verify) was inspired by Cloudflare's `security-audit-skill`.
- **Source Files Inspected:** `SKILL.md`, `references/*` (5 files), `scripts/*` (5 files), `steering/*` (12 files).

## Adaptations Made for Sōgō

1. **Sōgō Frontmatter Normalization:** Updated `SKILL.md` frontmatter to use top-level `category: dev-engineering`, `tags: [security, audit, threat-modeling]`, and `license: Apache-2.0`, with a concise harness-agnostic trigger `description`.
2. **Security & Script Audit (`references/security.md`):** Audited all 5 scripts (`scan_db.py`, `rank_files.py`, `finalize.py`, `validate-findings.cjs`, `pentest.py`) for subprocess safety, network/filesystem footprints, and absence of silent downloads/installs; documented full footprints and threat boundaries in `references/security.md` and linked it from `SKILL.md`.
3. **Harness-Agnostic Steering:** Replaced Claude-specific `Task tool` wording in `steering/hunting.md` with generic parallel subagent task instructions.
4. **Removed Broken Script Reference:** Replaced the non-existent `scripts/run_scan.py` command in `steering/remediation.md` with guidance pointing to the actual SAST/DAST/validation workflow (`scripts/pentest.py` and `steering/validation.md`).
