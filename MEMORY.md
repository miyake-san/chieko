# MEMORY — Migração Chieko Python → Rust

> Leia este arquivo primeiro numa sessão nova. Atualize-o ao fim de cada sessão (seção 5).
> Última atualização: 2026-12-09 (scaffold Rust + executor + paridade) · tudo commitado em `d67e54a` (feito pelo dono), exceto os ajustes posteriores (FMT-1/2, `kit-fsm-sqlite` no harness).

## 1. Estado atual

- Fase: **0 → scaffold de código criado (2026-12-09)**. Workspace Cargo com 15 crates em `crates/` (ver [`crates/README.md`](crates/README.md)): `kit-*` (genéricos/reutilizáveis: safe-path, frontmatter, web-fetch, mcp, fsm), `chieko-core/store/research`, 5 servidores MCP, `chieko-cli`, `chieko-web`.
- Gate local: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` e `cargo test --workspace` (160 testes incl. doctests) **verdes**. Servidor MCP smoke-testado via stdio (initialize/tools/list). `scripts/check-kit-independence.sh` + `.github/workflows/rust.yml` criados (CI Python intocado).
- **Não validado**: MSRV; transporte stdio contra Claude Desktop/Copilot (spike 0.5); comportamento de clientes reais com `server/discover`/versões de protocolo MCP (legacy 2024-11-05…2025-11-25 + moderno 2026-07-28 implementados, 🔶 sem cliente real); backend YAML `serde_yaml_ng` é provisório (spike 0.6); não há golden corpus gerado a partir do Python (paridade só por leitura do código).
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
   - **Log de eventos em SQLite** (`RunStore = kit_fsm_sqlite::SqliteEventStore`, arquivo `harness-runs.db` ao lado do `db_path`): uma pesquisa desconhecida ao processo é **retomada do log** (`slot()` valida UUID e recusa run sem eventos). Verificado com **2 processos reais** do binário: o processo novo devolveu a mesma tarefa com o mesmo `task_id`.
   - **Limitações conhecidas**: SQLite síncrono dentro do loop async (bloqueia por instantes); sem teste de concorrência entre 2 processos escrevendo no MESMO run, nem de disco cheio; retries de fetch/persist imediatos, sem backoff; fetches sequenciais; limite de 64 pesquisas simultâneas na memória; nunca testado com um agente/LLM real, só com respostas simuladas.
   - **Workspace**: `members` agora é glob (`crates/[!k]*`, `crates/kit/*`), então um crate com `Cargo.toml` e sem `src/` quebra TODO o workspace (aconteceu durante o trabalho paralelo). Domínio não pode começar com "k".

8. **Trabalho paralelo (agentes externos, 2026-12-09)** — relatórios em `docs/rust-migration/parallel/`:
   - **B `kit-fsm-sqlite`**: pronto (14 testes, clippy/fmt/independência verdes, concorrência 4 threads×50 appends sem seq repetido). **Integrado** ao `chieko-mcp-harness` (ver item 7). Ainda não testado com 2 processos escrevendo no mesmo run nem sob disco cheio.
   - **C `verificacao-fatos-externos.md`**: o agente NÃO abriu páginas primárias (só resumos de busca), então os "✅" dali = "confirmado por busca". KCL `v0.13.4` ficou em conflito (🔶).
   - ✅ **Spec MCP verificada em fonte primária (2026-12-09, por 2 subagentes lendo modelcontextprotocol.io)**: a revisão **atual é `2026-07-28`** (`/specification/versioning`: "The current protocol version is 2026-07-28"). Não há handshake: toda requisição declara `io.modelcontextprotocol/protocolVersion` em `_meta` e o servidor aceita/rejeita cada uma (`UnsupportedProtocolVersionError` lista as versões suportadas); servidores **MUST** implementar `server/discover` (clientes MAY chamá-lo antes; na stdio é a sonda do cliente). `initialize` fica só para as revisões *legacy* (`2025-11-25` e anteriores) e um servidor "dual-era" pode atender os dois (`initialize` seleciona semântica legacy no processo stdio). **~~Consequência: o `kit-mcp` só implementa o modo legacy~~ → RESOLVIDO em 2026-12-09 (feito por mim, não pela T-A): `kit-mcp` é agora *dual-era*** (`crates/kit/mcp/src/lib.rs`): `SUPPORTED_PROTOCOLS` ganhou `2025-11-25`; `MODERN_PROTOCOLS=["2026-07-28"]`; `server/discover` devolve `{resultType:"complete", supportedVersions, capabilities:{tools:{}}, _meta:{serverInfo}}`; a era vem de cada requisição (`_meta["io.modelcontextprotocol/protocolVersion"]` ausente → legacy inalterado; versão fora da lista → `-32022` com `data.supported/requested`; não-string ou `clientCapabilities` ausente → `-32602`); `resultType:"complete"` em `tools/list`/`tools/call` modernos. 11 testes novos (17 no crate), workspace verde, e verificado com o binário real `chieko-harness-server` por stdio (discover + moderno + versão inválida + sessão legacy). 🔶 Não testado com clientes reais (spike 0.5); `ttlMs/cacheScope/instructions` do discover não enviados (schema não lido); `ping` mantido nas duas eras (remoção na moderna não confirmada). A T-A (`kit-mcp-modern-report.md`) fica **dispensada** se ainda não despachada. **NÃO lido**: schema do resultado de `server/discover`, códigos de erro (`-32022`?), como `tools/list`/`tools/call` ficam sem `initialize`, seção Backward Compatibility, nem o que Claude Desktop/Copilot realmente enviam. GitHub tags falhou (timeout).
   - **Revisão das ADRs (`e91a52da`, [`adr-review-report.md`](docs/rust-migration/parallel/adr-review-report.md))**: verificados em fonte primária os campos de `server/discover` (`DiscoverResult`), erro `-32022` (`data.supported`/`data.requested`), sonda stdio (fallback em qualquer erro não moderno), remoções (`ping`, `logging/setLevel`), e o código publicado do `rmcp` 3.13.0 (`ProtocolVersion::KNOWN_VERSIONS` cobre todas as 5 revisões + testes dual-era; `rust-version = 1.88`, `edition = 2024`). Também verificados `serde_yaml` arquivado, `serde_yaml_ng` 0.10.0, `serde_norway` 0.9.42, `saphyr` 0.4.1 e `rusqlite` 0.43.0. Permanece não verificado: comportamento de clientes reais (Claude/Copilot/Cursor).
   - **A golden corpus (Codex)**: pronto e verificado por mim. `tests/golden/` (17 casos, fixado em HEAD `01c09c8` + sha256 do `uv.lock`, geração reproduzível via `scripts/golden/generate.py`) + `crates/parity-tests`. **14 casos idênticos byte a byte ao Python** (relatório, citações, extração HTML, tools dos 5 servidores MCP), 3 divergências deliberadas afirmadas (RE-11, RE-12, MCP-8). 2 findings de formato do `.md` (FINDING-1/2) **resolvidos por decisão do dono (2026-12-09): aceitar o formato aditivo** → registrados como **FMT-1/FMT-2** no changelog; os testes agora comparam por equivalência semântica (mesmas chaves de topo e valores; só `sources` pode ter `id/source_type/accessed_at` a mais), validados por mutação (o teste falha se o contrato é quebrado). Interoperabilidade real verificada nos dois sentidos com o código legado. Nenhum `#[ignore]` restante (223 testes).
   - ⚠️ O lock do legado traz `mcp==2.0.0`, que não expõe mais `Server.list_tools()/call_tool()`; o gerador usa um shim em memória só para chamar os closures reais. Ou seja, os servidores MCP **Python** podem nem subir com o lock atual — o oráculo MCP são as funções, não um servidor rodando. Cobertura que o corpus NÃO tem: busca FTS/ranking, tags merge/delete, sessões (SQLite), CLI, API web, stdio real.

9. **Rodada 2 de agentes paralelos** (prompts entregues ao dono em 2026-12-09; relatórios esperados em `docs/rust-migration/parallel/`): **T-A** `kit-mcp` dual-era (`server/discover` + `_meta.protocolVersion`, mantendo o legacy intacto) → `kit-mcp-modern-report.md`; **T-B** limpeza de CI/docs com caminhos antigos + rodar o pytest do legado de verdade → `ci-docs-report.md`; **T-C** ampliação do corpus (FTS, tags, sessões, CLI, API web, tools/list e stdio dos binários Rust) → `golden2-report.md`. Disjuntas por diretório (T-A: `crates/kit/mcp`; T-B: CI/docs; T-C: `tests/golden`, `scripts/golden`, `crates/parity-tests`). **Não despachado** (aguarda OK do dono): hotfix 🔴 no Python (MCP-1/2/3, WEB-1, RE-7), ADRs 007–015.

## 3. Pendências e armadilhas

- **CI & docs legado**: atualizados para `.legacy-python/` em `a2c9739` ([`ci-docs-report.md`](docs/rust-migration/parallel/ci-docs-report.md)); `pytest` passa (64 + 6 budget), mas `ruff` (50 erros) e `mypy` (63 erros, `mcp==2.0.0`) falham com dívidas pré-existentes no legado. `rust.yml` cobre o workspace Rust.
- **ADRs**: **ADR-007 `Accepted`** (2026-12-09, após respostas D1/D2/D6/D7 do dono; emenda à ADR-001 R4/C4 agora ativa). **ADR-008 a ADR-015** estão todas escritas como `Proposed` em `docs/adr/`: `011–013` revisadas contra fontes primárias em `e91a52da` ([`adr-review-report.md`](docs/rust-migration/parallel/adr-review-report.md)); `008–010, 014, 015` cobrem a Fase 6 (obrigatória na 1ª release por **D7 = `sim`**). Pendências para aceitar `008–015`: spike de **clientes reais** (012), spike YAML (011), hotfix Python 0.8 + teste de DNS-rebinding (013), teste ponta a ponta com LLM real + `spawn_blocking`/contenção multiprocesso (008–010), verificação primária de `okf`/`SPEC.md` (015) e esclarecer **D3 ("1 binário por servidor") vs D6 ("um único binário")**.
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

1. ~~Ler o doc 00; o dono responde D1–D8~~ respondido em 2026-12-09 (D1=strangler, D2=`crates/`, D6=binário único + rigidez do compilador + falta de deep research em Rust, D7=`sim`, D8=`sim`). Falta só esclarecer D3 (8 binários) vs D6 ("um único binário").
2. **0.3/0.4**: `cd .legacy-python && uv sync --frozen` e rodar testes/servidores; gerar `tests/golden/` (relógio fixo).
3. **0.8**: hotfix 🔴 de segurança no Python (PR separado).
4. **0.5/0.6**: spikes `rmcp` 3.13 / clientes reais (Claude Desktop/Copilot/Cursor) e parser YAML (`serde_yaml_ng` vs `serde_norway` vs `saphyr`).
5. **0.9**: re-verificar fatos externos dos docs 4–9 (Restate, KCL/Dapr, OKF, provedores/router, Strands) em fontes primárias.
6. ~~Escrever ADR-007 a ADR-015, emendar ADR-001 R4, aceitar 007~~ **ADR-007 `Accepted`** (emenda ADR-001 R4/C4 ativa) e **ADR-008–015** escritas (`Proposed`). Próximo: fechar spikes/testes de aceite para mover `008–015` para `Accepted` antes do release.
7. ~~Criar `Cargo.toml` + `crates/core`~~ feito (scaffold). Próximo: gerar golden corpus do Python (precisa `uv sync`, rede) e comparar com Rust; integrar os relatórios dos agentes paralelos (`docs/rust-migration/parallel/`); trocar o log em memória do `chieko-mcp-harness` por `kit-fsm-sqlite`; modo BYOK do executor (portas `Search`/`Llm` próprias); ajustar CI/docs que citam caminhos antigos.

## 6. Mapa rápido

| O quê | Onde |
|---|---|
| Arquitetura-alvo (Mermaid) e propostas de ADR | `docs/rust-migration/00-iniciar-migracao-rust.md` |
| Plano, riscos, esqueleto ADR-007 | `docs/rust-migration/handoff-10-migration-plan.md` |
| Pesquisas e validação | `docs/research/` |
| ADRs vigentes | `docs/adr/` |
| Código legado (temporário) | `.legacy-python/` |
