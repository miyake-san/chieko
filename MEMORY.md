# MEMORY — Migração Chieko Python → Rust

> Leia este arquivo primeiro numa sessão nova. Atualize-o ao fim de cada sessão (seção 5).
> Última atualização: 2026-12-09 (scaffold Rust) · commit base `01c09c8` (alterações **não commitadas**).

## 1. Estado atual

- Fase: **0 → scaffold de código criado (2026-12-09)**. Workspace Cargo com 15 crates em `crates/` (ver [`crates/README.md`](crates/README.md)): `kit-*` (genéricos/reutilizáveis: safe-path, frontmatter, web-fetch, mcp, fsm), `chieko-core/store/research`, 5 servidores MCP, `chieko-cli`, `chieko-web`.
- Gate local: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` e `cargo test --workspace` (160 testes incl. doctests) **verdes**. Servidor MCP smoke-testado via stdio (initialize/tools/list). `scripts/check-kit-independence.sh` + `.github/workflows/rust.yml` criados (CI Python intocado).
- **Não validado**: MSRV; transporte stdio contra Claude Desktop/Copilot (spike 0.5); versões de protocolo MCP aceitas (2024-11-05/2025-03-26/2025-06-18, 🔶); backend YAML `serde_yaml_ng` é provisório (spike 0.6); não há golden corpus gerado a partir do Python (paridade só por leitura do código).
- Toolchain local: `rustc 1.100.1`, `cargo 1.100.1`.
- Nada do Python foi executado (sem `.venv`; `uv sync` não rodou). Comportamentos de PyYAML/BS4/Rich/Jinja2/`mcp` seguem 🔶 inferidos.

## 2. O que foi feito (2026-12-09)

1. **Validação das pesquisas** — [`docs/research/validacao-das-pesquisas.md`](docs/research/validacao-das-pesquisas.md) cobre os docs [A] e [B] com fontes primárias (feito por sessão anterior). Nesta sessão: validação de **consistência** dos 7 outros docs e checagem local de toolchain; consolidada na §2 de `docs/rust-migration/00-iniciar-migracao-rust.md`. **Fatos externos dos docs 4–9 (Restate, KCL/Dapr, OKF, router, provedores, Strands) NÃO foram re-verificados.**
2. **Documento de início** — [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md): arquitetura em Mermaid (contêineres, sequência, dependências entre crates), tabela de validação, propostas **ADR-007 a 015** (Proposed, só resumos), plano em fases, decisões D1–D8, regras de remoção do legado.
3. **README** atualizado: aviso de migração, nova estrutura, links. `docs/rust-migration/README.md` aponta para o doc 00.
4. **Legado movido** com `git mv` para [`.legacy-python/`](.legacy-python/): `packages/ mcp/ apps/ tests/ pyproject.toml uv.lock examples/workflows examples/__init__.py`.

5. **Scaffold Rust** (sessão seguinte) — decisões que divergem dos handoffs:
   - Nomes `kit-*` (não `chieko-web-fetch`/`chieko-mcp-common`): camada genérica sem dependência de `chieko-*`, imposta por script de CI.
   - **Transporte MCP próprio** (JSON-RPC stdio mínimo em `kit-mcp`) em vez de `rmcp`; trocar após o spike 0.5 se necessário.
   - Traits com `async fn` nativo + genéricos (sem `dyn`).
   - Mudanças deliberadas vs Python: [`docs/rust-migration/CHANGELOG-vs-python.md`](docs/rust-migration/CHANGELOG-vs-python.md) (MCP-7/9 não tratados).
6. **Máquina de pesquisa** (`chieko-research::machine`, sobre `kit-fsm`): `Idle→Searching→Fetching→Assessing→(Searching|Synthesizing)→Persisting→Done|Failed`. Reducer puro; LLM só devolve dados (`GapCheck`/`Synthesis`), regra decide pelos budgets; citações `[n]` verificadas no reducer; retry fixo; relógio vem em `Started{at}`; eventos duplicados/fora de ordem são erro e não vão ao log. O reducer conta as falhas por efeito (o evento não carrega `attempt`) e `ResearchState::outstanding()` deriva o trabalho em aberto do estado — necessário porque `Run::pending` só guarda os efeitos do ÚLTIMO evento e perderia o resto de um fan-out após uma queda. `Verifying` é instantâneo (não é fase); Ranking/Screening/classificador (doc §3.2) não existem.
7. **Executor modo harness** (`chieko-executor` + `chieko-mcp-harness`, bin `chieko-harness-server`): o agente chamador faz `Search` e `CallLlm` (tarefas com `task_id` = sha256(run, rodada, tentativa, chave) → idempotente após reinício, muda após falha); o executor faz `Fetch` (via `Fetcher`/guard SSRF; texto truncado a 20k chars no log) e `Persist` (`VaultPersister`: item com id UUIDv5(run_id), tag `research`, seção `## Sources`). Submissão repetida/obsoleta → erro sem gravar. Tools: `research_start/next/submit` (todas `mutating`). Smoke test stdio OK com o binário real.
   - **Limitações conhecidas**: log de eventos em **memória** (`RunStore = MemoryStore`; reiniciar o servidor perde pesquisas em andamento) — trocar por `kit-fsm-sqlite` quando a tarefa B (agente paralelo) for integrada; retries de fetch/persist são imediatos, sem backoff; fetches sequenciais; limite de 64 pesquisas simultâneas; nunca testado com um agente/LLM real, só com respostas simuladas.
   - **Workspace**: `members` agora é glob (`crates/[!k]*`, `crates/kit/*`), então um crate com `Cargo.toml` e sem `src/` quebra TODO o workspace (aconteceu durante o trabalho paralelo). Domínio não pode começar com "k".

8. **Trabalho paralelo (agentes externos, 2026-12-09)** — relatórios em `docs/rust-migration/parallel/`:
   - **B `kit-fsm-sqlite`**: pronto (14 testes, clippy/fmt/independência verdes, concorrência 4 threads×50 appends sem seq repetido). **Ainda não integrado** a nada; falta só trocar `RunStore` no `chieko-mcp-harness` e reabrir runs desconhecidas a partir do log. Não testado entre processos nem sob disco cheio.
   - **C `verificacao-fatos-externos.md`**: afirma que a revisão vigente do MCP é `2026-07-28` (sem `initialize`) — se for verdade, o `kit-mcp` só fala o handshake legado. ⚠️ **Não confiar ainda**: o agente NÃO abriu páginas primárias (só resumos de busca; `curl` deu 403), então "✅" ali = "confirmado por busca", não "lido na fonte". Verificar a spec do MCP antes de mexer no `kit-mcp`. KCL `v0.13.4` ficou em conflito (🔶).
   - **A golden corpus (Codex)**: pronto e verificado por mim. `tests/golden/` (17 casos, fixado em HEAD `01c09c8` + sha256 do `uv.lock`, geração reproduzível via `scripts/golden/generate.py`) + `crates/parity-tests`. **14 casos idênticos byte a byte ao Python** (relatório, citações, extração HTML, tools dos 5 servidores MCP), 3 divergências deliberadas afirmadas (RE-11, RE-12, MCP-8). 2 testes `#[ignore]` = `tests/golden/FINDINGS.md`: FINDING-1 (fontes no `.md` levam `id/source_type/accessed_at` a mais) e FINDING-2 (aspas duplas, UUID/datas entre aspas, `\n` final). **São só bytes**: verifiquei a interoperabilidade real nos dois sentidos (Rust escreve → `MarkdownStorage.load` do Python lê título/tags `yes` e `2025-01-01`/acentos corretos; Python escreve → `chieko reindex` + `search` do Rust acha). Decisão pendente: aceitar o formato aditivo (recomendado) ou exigir bytes idênticos.
   - ⚠️ O lock do legado traz `mcp==2.0.0`, que não expõe mais `Server.list_tools()/call_tool()`; o gerador usa um shim em memória só para chamar os closures reais. Ou seja, os servidores MCP **Python** podem nem subir com o lock atual — o oráculo MCP são as funções, não um servidor rodando. Cobertura que o corpus NÃO tem: busca FTS/ranking, tags merge/delete, sessões (SQLite), CLI, API web, stdio real.

## 3. Pendências e armadilhas

- **CI quebrado de propósito**: `.github/workflows/ci.yml`, `.pre-commit-config.yaml`, `CONTRIBUTING.md`, `ARCHITECTURE.md`, `ROADMAP.md`, `.github/copilot-instructions.md` ainda citam os caminhos antigos. Resolver na Fase 0 (CI dual com `working-directory: .legacy-python`).
- **ADRs 007–015 só existem como resumo** no doc 00; falta escrever os arquivos em `docs/adr/` com o template (9 dimensões + Skeptical Review) e emendar a **ADR-001 R4** ("manter Python/uv").
- **Vulnerabilidades 🔴 ainda presentes no Python** (MCP-1/2/3, WEB-1, SSRF RE-7): hotfix é a tarefa 0.8 e **não foi feito**.
- Compliance: modo A2 (assinatura consumidor Anthropic/Google em app de terceiros) está **fora**. Não usar `ressrf`, `llm-observatory-sdk`, Nimble v3/v4; `backon` no lugar de `backoff`; `rmcp` ≥ 3.12.
- **Apagar `.legacy-python/` só quando**: Fases 1–5 concluídas + golden corpus passando em Rust + configs de cliente apontando para binários Rust + CI Rust único. Comando: `git rm -r .legacy-python` (Fase 7).

## 4. Fluxo de handoffs

Cada handoff é autocontido (em `docs/rust-migration/`). Ordem de leitura para recomeçar:

```
MEMORY.md
 └─ docs/rust-migration/00-iniciar-migracao-rust.md   (arquitetura + ADRs + validação)
     └─ handoff-10 (plano)  →  handoff-01 (restrições das ADRs, D1–D6)
         └─ por fase:
            Fase 0  → handoff-09 (golden corpus, CI)      + handoff-07 §1 (mcp 2.0.0)
            Fase 1  → handoff-02 (core) → handoff-03 (store/KB — maior risco)
            Fase 2  → handoff-05 (research + web-fetch)
            Fase 3  → handoff-07 (MCP; maior superfície de segurança)
            Fase 4/5→ handoff-08 (CLI, web)
            Fase 6  → handoff-04 (graph), handoff-06 (article) + docs/research/* (FSM, log, router, memória)
```

Protocolo de passagem de bastão (use ao encerrar qualquer sessão):

1. Concluir o item e rodar o gate da fase (checklist do handoff correspondente).
2. Atualizar §1, §2 e §5 deste arquivo (o quê, por quê, o que falta).
3. Commit pequeno por item; ADR nova → `Proposed`, e `Accepted` só na PR que a implementa.
4. Registrar decisões do dono (D1–D8) na ADR respectiva, não aqui.
5. Se um fato externo foi verificado, marcar ✅ na pesquisa; se refutado, ❌ + *(rev.)*.

## 5. Próximos passos (ordem)

1. Ler o doc 00; o dono responde D1–D8 (defaults sugeridos no doc).
2. **0.3/0.4**: `cd .legacy-python && uv sync --frozen` e rodar testes/servidores; gerar `tests/golden/` (relógio fixo).
3. **0.8**: hotfix 🔴 de segurança no Python (PR separado).
4. **0.5/0.6**: spikes `rmcp` (stdio contra Claude Desktop/Copilot) e parser YAML.
5. **0.9**: re-verificar fatos externos dos docs 4–9.
6. Escrever ADR-007/011/012/013 em `docs/adr/`, emendar ADR-001 R4, marcar `Accepted`.
7. ~~Criar `Cargo.toml` + `crates/core`~~ feito (scaffold). Próximo: gerar golden corpus do Python (precisa `uv sync`, rede) e comparar com Rust; integrar os relatórios dos agentes paralelos (`docs/rust-migration/parallel/`); trocar o log em memória do `chieko-mcp-harness` por `kit-fsm-sqlite`; modo BYOK do executor (portas `Search`/`Llm` próprias); ajustar CI/docs que citam caminhos antigos.

## 6. Mapa rápido

| O quê | Onde |
|---|---|
| Arquitetura-alvo (Mermaid) e propostas de ADR | `docs/rust-migration/00-iniciar-migracao-rust.md` |
| Plano, riscos, esqueleto ADR-007 | `docs/rust-migration/handoff-10-migration-plan.md` |
| Pesquisas e validação | `docs/research/` |
| ADRs vigentes | `docs/adr/` |
| Código legado (temporário) | `.legacy-python/` |
