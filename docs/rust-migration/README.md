# Migração do Chieko para Rust — série de handoffs

Resultado da varredura do repositório (commit `01c09c8`, `main`) com vistas à reescrita em Rust.
Cada handoff é autocontido: papel do componente, contrato a preservar, bugs encontrados, mapeamento
para Rust, decisões em aberto e checklist de aceite.

**Comece por:** [`00-iniciar-migracao-rust.md`](00-iniciar-migracao-rust.md) (arquitetura, validação, ADRs 007–015), depois [`handoff-10-migration-plan.md`](handoff-10-migration-plan.md) (síntese e plano),
depois [`handoff-01`](handoff-01-repo-overview-and-adr-constraints.md).

| # | Documento | Escopo | Prioridade de portagem |
|---|---|---|---|
| 01 | [Visão geral e restrições das ADRs](handoff-01-repo-overview-and-adr-constraints.md) | inventário, tooling, conflito ADR-001 R4, decisões D1–D6 | — |
| 02 | [`core`](handoff-02-core.md) | modelos, interfaces, config, logging | Fase 1 |
| 03 | [`knowledge-base`](handoff-03-knowledge-base.md) | Markdown + SQLite FTS5 (**contrato de dados**) | Fase 1 (maior risco) |
| 04 | [`knowledge-graph`](handoff-04-knowledge-graph.md) | grafo de entidades (**sem consumidores**) | Fase 6 / adiável |
| 05 | [`research-engine`](handoff-05-research-engine.md) | sessões, coletor web, citações, relatório | Fase 2 |
| 06 | [`article-generator`](handoff-06-article-generator.md) | templates Jinja2 (só usado em exemplo) | Fase 6 / adiável |
| 07 | [Servidores MCP](handoff-07-mcp-servers.md) | 5 servidores, 18 tools, **vulnerabilidades** | Fase 3 |
| 08 | [CLI e API Web](handoff-08-apps-cli-web.md) | 6 comandos, 6 rotas | Fases 4–5 |
| 09 | [Testes, CI, tooling, exemplos](handoff-09-tests-ci-tooling.md) | estratégia de paridade, golden corpus | Fase 0 |
| 10 | [Plano de migração](handoff-10-migration-plan.md) | fases, layout de crates, riscos, esqueleto da ADR-007 | — |

Legenda de severidade usada nos catálogos de bugs: 🔴 crítico · 🟠 relevante · 🟡 dívida · ⚪ cosmético.
🔶 = comportamento de biblioteca **inferido**, não executado; confirmar com o golden corpus.

> Nenhum arquivo de código foi alterado: esta série é só documentação (`docs/rust-migration/`).
