# MEMORY — Migração Chieko Python → Rust

> Leia este arquivo primeiro numa sessão nova. Atualize-o ao fim de cada sessão (seção 5).
> Última atualização: 2026-12-09 (Onda 1 + kits Phase 6 + hardening + hotfix Python) · commits até `16c09fa`, com trabalho local ainda não commitado (`hardening`, `kit-router`, `kit-memory-export`, `.legacy-python` hotfix, `passo-a-passo-verificacao-spikes.md`).

## 1. Estado atual

- Fase: **0 → Paridade + Spikes + Kits Phase 6 implementados (2026-12-09)**. Workspace Cargo com **22 crates** em `crates/` (ver [`crates/README.md`](crates/README.md)): **9 `kit-*`** (`safe-path`, `frontmatter`, `web-fetch`, `mcp`, `fsm`, `fsm-sqlite`, `llm`, `router`, `memory-export`), `chieko-core/store/research/executor`, 6 servidores MCP (5 + `harness`), `chieko-cli`, `chieko-web`, `parity-tests` e `chieko-spikes` (descartável).
- Gate local: `cargo fmt --check`, `scripts/check-kit-independence.sh` e `cargo clippy --workspace --all-targets -- -D warnings` **verdes** no workspace inteiro; `cargo test` verde em `kit-router`, `kit-memory-export`, `kit-fsm-sqlite`, `chieko-executor`, `chieko-mcp-harness`, `chieko-spikes` (`mcp_spike` + `yaml_spike`) e `hardening` (107 testes em rodada isolada). `kit-llm` estágio 2: **87 testes** verdes (fmt/clippy `-p kit-llm` ok); o cliente agora usa `.no_proxy()` (o HTTP 400 `"Direct IP access is not allowed"` do proxy de sandbox não foi reproduzido nesta rodada, então não está confirmado que sumiu lá).
- **Não validado**: MSRV; comportamento de **clientes MCP reais** (Claude Desktop/Code, Copilot, Cursor — roteiro em [`passo-a-passo-verificacao-spikes.md`](docs/rust-migration/passo-a-passo-verificacao-spikes.md)); teste ponta a ponta do `chieko-harness-server` com LLM real; calibração humana do `RubricJudge`; chamadas reais a provedores LLM (Gemini Interactions e Anthropic já lidos em fonte primária em 2026-12-09, parte por resumo; OpenAI/OpenRouter/NIM/xAI e OKF `SPEC.md` não); `Persister::persist` segue síncrono no `executor` e `chieko-mcp-harness` ainda usa `HarnessDriver::open` síncrono.
- Toolchain local: `rustc 1.100.1`, `cargo 1.100.1`. Python legado (`pytest 9.1.1`, `uv 0.13.5`) tem `64 passed` + `6` budget + testes de hotfix; `ruff` (50) e `mypy` (63) falham por dívida pré-existente.

## 2. O que foi feito (2026-12-09)

1. **Validação das pesquisas** — [`docs/research/validacao-das-pesquisas.md`](docs/research/validacao-das-pesquisas.md) cobre os docs [A] e [B] com fontes primárias (feito por sessão anterior). Nesta sessão: validação de **consistência** dos 7 outros docs e checagem local de toolchain; consolidada na §2 de `docs/rust-migration/00-iniciar-migracao-rust.md`. **Fatos externos dos docs 4–9 (Restate, KCL/Dapr, OKF, router, provedores, Strands) NÃO foram re-verificados.**
2. **Documento de início** — [`docs/rust-migration/00-iniciar-migracao-rust.md`](docs/rust-migration/00-iniciar-migracao-rust.md): arquitetura em Mermaid (contêineres, sequência, dependências entre crates), tabela de validação, propostas **ADR-007 a 015** (Proposed, só resumos), plano em fases, decisões D1–D8, regras de remoção do legado.
3. **README** atualizado: aviso de migração, nova estrutura, links. `docs/rust-migration/README.md` aponta para o doc 00.
4. **Legado movido** com `git mv` para [`.legacy-python/`](.legacy-python/): `packages/ mcp/ apps/ tests/ pyproject.toml uv.lock examples/workflows examples/__init__.py`.

5. **Scaffold Rust** (sessão seguinte) — decisões que divergem dos handoffs:
   - Nomes `kit-*` (não `chieko-web-fetch`/`chieko-mcp-common`): camada genérica sem dependência de `chieko-*`, imposta por script de CI.
   - **Transporte MCP**: começou próprio (JSON-RPC stdio mínimo em `kit-mcp`). **Decisão do dono em 2026-12-09 ([ADR-012](docs/adr/ADR-012-binary-topology-and-mcp-transport.md)): adotar `rmcp` 3.13** para garantir HTTP + OAuth no futuro (roadmap Phase 6), como adaptador DENTRO do `kit-mcp` (a API pública e os 6 servidores não mudam). **Ainda não implementado.** O spike (`spikes-report.md`) recomendava manter o `kit-mcp` só por custo (76 × 40 pacotes, +40% de binário) e achou 5 divergências de contrato a neutralizar (tool inexistente, método desconhecido pré-initialize, JSON malformado, `discover` sem `_meta`, `$schema`). ⚠️ O `auth` do `rmcp` é **do lado cliente**: do lado servidor ele só dá o transporte HTTP (`tower::Service`); a validação de token/OAuth é nossa.
   - Traits com `async fn` nativo + genéricos (sem `dyn`).
   - Mudanças deliberadas vs Python: [`docs/rust-migration/CHANGELOG-vs-python.md`](docs/rust-migration/CHANGELOG-vs-python.md) (MCP-7/9 não tratados).
6. **Máquina de pesquisa** (`chieko-research::machine`, sobre `kit-fsm`): `Idle→Searching→Fetching→Assessing→(Searching|Synthesizing)→Persisting→Done|Failed`. Reducer puro; LLM só devolve dados (`GapCheck`/`Synthesis`), regra decide pelos budgets; citações `[n]` verificadas no reducer; retry fixo; relógio vem em `Started{at}`; eventos duplicados/fora de ordem são erro e não vão ao log. O reducer conta as falhas por efeito (o evento não carrega `attempt`) e `ResearchState::outstanding()` deriva o trabalho em aberto do estado — necessário porque `Run::pending` só guarda os efeitos do ÚLTIMO evento e perderia o resto de um fan-out após uma queda. `Verifying` é instantâneo (não é fase); Ranking/Screening/classificador (doc §3.2) não existem.
7. **Executor modo harness** (`chieko-executor` + `chieko-mcp-harness`, bin `chieko-harness-server`): o agente chamador faz `Search` e `CallLlm` (tarefas com `task_id` = sha256(run, rodada, tentativa, chave) → idempotente após reinício, muda após falha); o executor faz `Fetch` (via `Fetcher`/guard SSRF; texto truncado a 20k chars no log) e `Persist` (`VaultPersister`: item com id UUIDv5(run_id), tag `research`, seção `## Sources`). Submissão repetida/obsoleta → erro sem gravar. Tools: `research_start/next/submit` (todas `mutating`). Smoke test stdio OK com o binário real.
   - **Log de eventos em SQLite** (`RunStore = kit_fsm_sqlite::SqliteEventStore`, arquivo `harness-runs.db` ao lado do `db_path`): uma pesquisa desconhecida ao processo é **retomada do log** (`slot()` valida UUID e recusa run sem eventos). Verificado com **2 processos reais** do binário: o processo novo devolveu a mesma tarefa com o mesmo `task_id`.
   - **Limitações conhecidas (atualizadas após hardening)**: `SqliteEventStore::append` no `executor` agora usa `spawn_blocking` + `open_async` (novo `LogDiverged`); `chieko-mcp-harness` ainda usa `HarnessDriver::open` síncrono; `Persister::persist` segue síncrono; sem teste de disco cheio (`ENOSPC`); retries de fetch/persist imediatos, sem backoff; fetches sequenciais; limite de 64 pesquisas na memória; nunca testado com LLM real.
   - **Workspace**: `members` agora é glob (`crates/[!k]*`, `crates/kit/*`), então um crate com `Cargo.toml` e sem `src/` quebra TODO o workspace (aconteceu durante o trabalho paralelo). Domínio não pode começar com "k".

8. **Trabalho paralelo (agentes externos, 2026-12-09)** — relatórios em `docs/rust-migration/parallel/`:
   - **B `kit-fsm-sqlite`**: pronto (14 testes, clippy/fmt/independência verdes, concorrência 4 threads×50 appends sem seq repetido). **Integrado** ao `chieko-mcp-harness` (ver item 7). Ainda não testado com 2 processos escrevendo no mesmo run nem sob disco cheio.
   - **C `verificacao-fatos-externos.md`**: o agente NÃO abriu páginas primárias (só resumos de busca), então os "✅" dali = "confirmado por busca". KCL `v0.13.4` ficou em conflito (🔶).
   - ✅ **Spec MCP verificada em fonte primária (2026-12-09, por 2 subagentes lendo modelcontextprotocol.io)**: a revisão **atual é `2026-07-28`** (`/specification/versioning`: "The current protocol version is 2026-07-28"). Não há handshake: toda requisição declara `io.modelcontextprotocol/protocolVersion` em `_meta` e o servidor aceita/rejeita cada uma (`UnsupportedProtocolVersionError` lista as versões suportadas); servidores **MUST** implementar `server/discover` (clientes MAY chamá-lo antes; na stdio é a sonda do cliente). `initialize` fica só para as revisões *legacy* (`2025-11-25` e anteriores) e um servidor "dual-era" pode atender os dois (`initialize` seleciona semântica legacy no processo stdio). **~~Consequência: o `kit-mcp` só implementa o modo legacy~~ → RESOLVIDO em 2026-12-09 (feito por mim, não pela T-A): `kit-mcp` é agora *dual-era*** (`crates/kit/mcp/src/lib.rs`): `SUPPORTED_PROTOCOLS` ganhou `2025-11-25`; `MODERN_PROTOCOLS=["2026-07-28"]`; `server/discover` devolve `{resultType:"complete", supportedVersions, capabilities:{tools:{}}, _meta:{serverInfo}}`; a era vem de cada requisição (`_meta["io.modelcontextprotocol/protocolVersion"]` ausente → legacy inalterado; versão fora da lista → `-32022` com `data.supported/requested`; não-string ou `clientCapabilities` ausente → `-32602`); `resultType:"complete"` em `tools/list`/`tools/call` modernos. 11 testes novos (17 no crate), workspace verde, e verificado com o binário real `chieko-harness-server` por stdio (discover + moderno + versão inválida + sessão legacy). 🔶 Não testado com clientes reais (spike 0.5); `ttlMs/cacheScope/instructions` do discover não enviados (schema não lido); `ping` mantido nas duas eras (remoção na moderna não confirmada). A T-A (`kit-mcp-modern-report.md`) fica **dispensada** se ainda não despachada. **NÃO lido**: schema do resultado de `server/discover`, códigos de erro (`-32022`?), como `tools/list`/`tools/call` ficam sem `initialize`, seção Backward Compatibility, nem o que Claude Desktop/Copilot realmente enviam. GitHub tags falhou (timeout).
   - **Revisão das ADRs (`e91a52da`, [`adr-review-report.md`](docs/rust-migration/parallel/adr-review-report.md))**: verificados em fonte primária os campos de `server/discover` (`DiscoverResult`), erro `-32022` (`data.supported`/`data.requested`), sonda stdio (fallback em qualquer erro não moderno), remoções (`ping`, `logging/setLevel`), e o código publicado do `rmcp` 3.13.0 (`ProtocolVersion::KNOWN_VERSIONS` cobre todas as 5 revisões + testes dual-era; `rust-version = 1.88`, `edition = 2024`). Também verificados `serde_yaml` arquivado, `serde_yaml_ng` 0.10.0, `serde_norway` 0.9.42, `saphyr` 0.4.1 e `rusqlite` 0.43.0. Permanece não verificado: comportamento de clientes reais (Claude/Copilot/Cursor).
   - **A golden corpus (Codex)**: pronto e verificado por mim. `tests/golden/` (17 casos, fixado em HEAD `01c09c8` + sha256 do `uv.lock`, geração reproduzível via `scripts/golden/generate.py`) + `crates/parity-tests`. **14 casos idênticos byte a byte ao Python** (relatório, citações, extração HTML, tools dos 5 servidores MCP), 3 divergências deliberadas afirmadas (RE-11, RE-12, MCP-8). 2 findings de formato do `.md` (FINDING-1/2) **resolvidos por decisão do dono (2026-12-09): aceitar o formato aditivo** → registrados como **FMT-1/FMT-2** no changelog; os testes agora comparam por equivalência semântica (mesmas chaves de topo e valores; só `sources` pode ter `id/source_type/accessed_at` a mais), validados por mutação (o teste falha se o contrato é quebrado). Interoperabilidade real verificada nos dois sentidos com o código legado. Nenhum `#[ignore]` restante (223 testes).
   - ⚠️ O lock do legado traz `mcp==2.0.0`, que não expõe mais `Server.list_tools()/call_tool()`; o gerador usa um shim em memória só para chamar os closures reais. Ou seja, os servidores MCP **Python** podem nem subir com o lock atual — o oráculo MCP são as funções, não um servidor rodando. Cobertura que o corpus NÃO tem: busca FTS/ranking, tags merge/delete, sessões (SQLite), CLI, API web, stdio real.

9. **Rodada 2 + Onda 1 concluídas (2026-12-09)** — relatórios em `docs/rust-migration/parallel/`:
   - **T-B CI/docs (`a2c9739`, [`ci-docs-report.md`](docs/rust-migration/parallel/ci-docs-report.md))**: CI, pre-commit e docs apontam para `.legacy-python/`; `pytest` 64 + 6 budget passam.
   - **T-C Golden v2 (`2cea8e1`, [`golden2-report.md`](docs/rust-migration/parallel/golden2-report.md))**: 48 casos (FTS, tags, sessões, CLI, web, `tools/list`, stdio real dos 5 binários). 1 finding novo (`FINDING-3`, glifos de tabela CLI vs Rich) ignorado com `#[ignore]`.
   - **`kit-llm` (`9d5c919`, [`kit-llm-report.md`](docs/rust-migration/parallel/kit-llm-report.md))**: contrato `LlmProvider`, `Capabilities`, `SseParser`, `OpenAiWireAdapter`, `GeminiAdapter` (48 testes).
   - **`kit-llm` estágio 2 (2026-12-09, mesmo relatório §§ 0, A–F)**: `AnthropicAdapter` (`/v1/messages`, `x-api-key`, `anthropic-version` padrão **`2026-10-21`** — valor dos exemplos atuais da doc —, `output_config.format` com recusa local de objeto sem `additionalProperties: false`, SSE Messages); **guarda SSRF** no `Transport` reutilizando `kit_web_fetch::is_forbidden_ip` (IP literal na validação + resolvedor DNS filtrado com pinning, `.no_proxy()`, `ProviderError::Blocked`). ⚠️ **Mudança incompatível: loopback agora exige opt-in** (`EndpointPolicy::loopback()`); rede privada só via `allow_private_hosts`; proxy corporativo não suportado. **Gemini Interactions conferido em fonte primária** (`aistudio.google.com/api-reference/interactions-api`, parte por resumo) e corrigido: histórico como `Step[]`, delta `{type:"arguments_delta",arguments}`, `response_format` no topo, `tool_choice` em `generation_config`, `function_result.result` como array. Docs Anthropic lidas em `platform.claude.com` (parte por resumo). `OpenAiPreset` + fixtures OpenRouter/NIM/xAI (**não** conferidas em fonte primária) e testes de timeout/limite de corpo. Mutação manual achou e corrigiu lacuna de teste na redação de chave sem prefixo conhecido. **Não verificado**: chamadas reais; tipo `"user_input"` do step de usuário Gemini; `temperature/top_p` no Interactions; TLS; DNS real (`SystemLookup`).
   - **Spikes 0.5 & 0.6 (`fd4c176`, [`spikes-report.md`](docs/rust-migration/parallel/spikes-report.md))**: YAML recomenda manter `serde_yaml_ng 0.10` (`saphyr` dá `SIGABRT` em nesting block ≥ 10k; achado: `kit-frontmatter/emit.rs` precisa escapar `\u{2028}`/`\u{7f}`); MCP recomenda manter `kit-mcp` (40 vs 76 crates; revisar K1/K2). Roteiro de clientes reais em [`passo-a-passo-verificacao-spikes.md`](docs/rust-migration/passo-a-passo-verificacao-spikes.md).
   - **Não commitados ainda**: **Hardening** ([`hardening-report.md`](docs/rust-migration/parallel/hardening-report.md) — 107 testes: pinning DNS/`HostGuard` `WEB-5` em loopback, 3 processos SQLite no mesmo `run_id`, `spawn_blocking` no `executor`); **`kit-router`** ([`kit-router-report.md`](docs/rust-migration/parallel/kit-router-report.md) — `RoutePolicy`, `backon`, `RubricJudge`, `proptest`, corrigiu `[[1]]`); **`kit-memory-export`** ([`memory-export-report.md`](docs/rust-migration/parallel/memory-export-report.md) — `OKF v0.3` com `type` obrigatório, `SKILL.md`, `Brief < 9k`, escrita atômica por hash, hooks); **Hotfix 🔴 Python** ([`python-hotfix-report.md`](docs/rust-migration/parallel/python-hotfix-report.md) — `MCP-1/2/3`, `WEB-1`, `RE-7/8` em `.legacy-python/`).

## 3. Pendências e armadilhas

- **CI & docs legado**: atualizados em `a2c9739`; `pytest` passa, mas `ruff` (50) e `mypy` (63, `mcp==2.0.0`) falham por dívida pré-existente. `rust.yml` cobre o Rust.
- **ADRs**: **ADR-007 `Accepted`** (emenda ADR-001 R4/C4 ativa). **ADR-008–015** estão como `Proposed` (atualizadas 011/012 com os spikes). Pendências para `Accepted`: clientes reais (012), escape `\u{2028}`/`\u{7f}` em `kit-frontmatter` (011), decisão `RE-7` no `tests/golden/mcp/web-search` após o hotfix Python (013), LLM real + `open_async`/compactação (008–010), `AnthropicAdapter` + verificação primária de Interactions/OKF `SPEC.md` (014/015), e esclarecer **D3 (8 binários) vs D6 ("um único binário")**.
- **Achados pendentes em código**: (1) `kit-frontmatter/emit.rs` escapar `\u{2028}`/`\u{2029}`/`\u{7f}`; (2) `kit-mcp` revisar K1 (`supportedVersions` no `discover`) e K2 (`tools/list` sem `initialize`/`_meta`); (3) ~~`kit-llm` `.no_proxy()`, `AnthropicAdapter`, guarda SSRF~~ feitos (estágio 2); falta gravar fixtures de chamadas reais e devolver blocos `thinking` da Anthropic no histórico; (4) `chieko-mcp-harness` migrar para `open_async` e rodar `Persister` via `spawn_blocking`.
- Compliance: modo A2 (assinatura consumidor Anthropic/Google) está **fora**. Não usar `ressrf`, `llm-observatory-sdk`, Nimble v3/v4; `backon` no lugar de `backoff`.
- **Apagar `.legacy-python/` só quando**: Fases 1–5 concluídas + golden corpus passando em Rust + configs de cliente apontando para binários Rust + CI Rust único (`git rm -r .legacy-python`, Fase 7).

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

1. ~~Ler o doc 00; o dono responde D1–D8~~ respondido (D1=strangler, D2=`crates/`, D6=binário único + rigidez do compilador + falta de deep research em Rust, D7=`sim`, D8=`sim`). Falta esclarecer **D3 (8 binários) vs D6 ("um único binário")**.
2. ~~0.3/0.4/0.8/0.5-local/0.6~~ **feitos**: corpus 48 casos (`2cea8e1`), hotfix Python (não commitado), spikes YAML e `rmcp` locais (`fd4c176`). **Dono:** rodar verificação em clientes MCP reais ([`passo-a-passo-verificacao-spikes.md`](docs/rust-migration/passo-a-passo-verificacao-spikes.md)) e atualizar `spikes-report.md`.
3. **Onda 2 (enquanto o dono testa clientes reais)**:
   - ~~`kit-llm`: `AnthropicAdapter`, SSRF no `EndpointPolicy`, checar Interactions API em fonte primária~~ **feito** (estágio 2); próximo: fixtures gravadas de chamadas reais (Anthropic, Gemini `Step[]`, OpenRouter/NIM/xAI) com chave do dono;
   - `kit-frontmatter` + `kit-mcp`: escapar `\u{2028}`/`\u{2029}`/`\u{7f}` em `emit.rs`; revisar K1/K2 do `kit-mcp`;
   - `tests/golden` + `parity-tests`: decidir `mcp/web-search` (`diverges:RE-7` vs `CHIEKO_ALLOW_PRIVATE_HOSTS=1`) e `FINDING-3`.
4. **0.9**: re-verificar fatos externos dos docs 4–9 (Restate, KCL/Dapr, OKF `SPEC.md`, provedores) em fontes primárias.
5. **Integração Phase 6 (obrigatória na 1ª release por D7=`sim`)**: conectar `kit-llm`, `kit-router` e `kit-memory-export` no `chieko-executor` (`Effect::ExportMemory`, BYOK), `chieko-cli` e `chieko-web`; migrar `chieko-mcp-harness` para `open_async` e `Persister` em `spawn_blocking`; rodar teste ponta a ponta com LLM real.
6. Mover **ADR-008–015** para `Accepted` conforme seus gates fecharem.

## 6. Mapa rápido

| O quê | Onde |
|---|---|
| Arquitetura-alvo (Mermaid) e propostas de ADR | `docs/rust-migration/00-iniciar-migracao-rust.md` |
| Plano, riscos, esqueleto ADR-007 | `docs/rust-migration/handoff-10-migration-plan.md` |
| Pesquisas e validação | `docs/research/` |
| ADRs vigentes | `docs/adr/` |
| Código legado (temporário) | `.legacy-python/` |
