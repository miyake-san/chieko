# Chieko → Rust: documento de início e mapa da migração

> **Última sincronização:** 2026-12-10 · **Status:** Em execução (**Fases 0–5 + Onda 3 + Onda 4A concluídas**; Onda 4B em andamento para fechar o app funcional local; [ADR-007](../adr/ADR-007-rewrite-platform-in-rust.md) e [ADR-012](../adr/ADR-012-binary-topology-and-mcp-transport.md) **`Accepted`**).
> **Base:** [`docs/research/`](../research/README.md) (9 documentos) + [`docs/rust-migration/`](README.md) (handoffs 01–10) + [`MEMORY.md`](../../MEMORY.md) + [`crates/README.md`](../../crates/README.md).
> **Código Python legado:** mantido em [`.legacy-python/`](../../.legacy-python/) como oráculo de paridade até a Fase 7 (ver §6).

Ordem deste documento: **(1) arquitetura Rust (estado pós-Onda 4A)** → (2) validação das pesquisas → (3) tabela de ADRs → (4) plano e status por fase → (5) decisões do dono (D1–D8) → (6) regras do legado.

---

## 1. Arquitetura-alvo e implementada (Rust)

### 1.1 Visão de contêineres

Princípio central (confirmado em todas as pesquisas e implementado em `crates/`): **núcleo sans-IO** + **separação estrita `kit-*` × `chieko-*`** (verificada em CI por [`scripts/check-kit-independence.sh`](../../scripts/check-kit-independence.sh)). Uma máquina de estados pura (`reduce(state, event) -> (state, Vec<Effect>)`) nunca faz I/O; o `chieko-executor` (`HarnessDriver` / `ByokRunner`) executa efeitos, persiste o log em `kit-fsm-sqlite` v2 e dispara `Effect::ExportMemory` para `kit-memory-export`.

```mermaid
flowchart TB
    subgraph Clients["Clientes"]
        H["Harness MCP<br/>Claude / Copilot / Cursor"]
        U["Usuário (terminal)"]
        W["Navegador / Cliente HTTP"]
    end

    subgraph Bins["8 Binários (crates bin — ADR-012 Accepted)"]
        MCPK["chieko-knowledge-server"]
        MCPR["chieko-research-server"]
        MCPW["chieko-web-search-server"]
        MCPF["chieko-filesystem-server"]
        MCPO["chieko-obsidian-server"]
        MCPH["chieko-harness-server"]
        CLI["chieko (CLI)"]
        WEB["chieko-web (axum, 127.0.0.1)"]
    end

    subgraph Domain["Domínio (chieko-*)"]
        CORE["chieko-core<br/>modelos serde, ChiekoConfig"]
        ST["chieko-store<br/>Vault .md, SQLite WAL/FTS5, sessões"]
        RES["chieko-research<br/>ResearchMachine (sans-IO), citações, relatório"]
        EXEC["chieko-executor<br/>HarnessDriver, ByokRunner, MemoryExportSink"]
        KG["chieko-knowledge-graph<br/>petgraph + GraphStore + PageRank/Hubs"]
        ART["chieko-article-generator<br/>5 templates determinísticos"]
        SET["chieko-settings (planejado — Onda 4B / ADR-016)<br/>settings.json em camadas + cache models.db"]
    end

    subgraph Kit["Kit Genérico (kit-* · zero dep em chieko-* · CI gate)"]
        KMCP["kit-mcp<br/>rmcp 3.13 (motor único, dual-era)"]
        KPATH["kit-safe-path<br/>safe_join"]
        KFM["kit-frontmatter<br/>YAML/MD determinístico"]
        KFETCH["kit-web-fetch<br/>SSRF guard + HTML"]
        KFSM["kit-fsm<br/>Machine sans-IO"]
        KSQL["kit-fsm-sqlite<br/>event log v2 + fsm_snapshots"]
        KLLM["kit-llm<br/>LlmProvider + ModelLister + SSE"]
        KROUT["kit-router<br/>RoutePolicy + RubricJudge"]
        KMEM["kit-memory-export<br/>OKF v0.3 / SKILL.md / Brief"]
    end

    subgraph Persist["Persistência Local"]
        MD[("Vault Markdown<br/>verdade")]
        DB[("chieko.db<br/>SQLite WAL + FTS5 + grafo")]
        RDB[("harness-runs.db<br/>fsm_events + fsm_snapshots")]
        EXP[("Bundle Exportado<br/>OKF / SKILL.md / Brief")]
    end

    H -->|"stdio JSON-RPC"| MCPK & MCPR & MCPW & MCPF & MCPO & MCPH
    U --> CLI
    W --> WEB

    MCPK & MCPR & MCPW & MCPF & MCPO & MCPH --> KMCP
    MCPK --> ST
    MCPR --> RES & ST
    MCPW --> KFETCH
    MCPF & MCPO --> KPATH
    MCPH --> EXEC & KSQL
    CLI --> ST & RES & KMEM
    WEB --> ST

    EXEC --> RES & ST & KSQL & KLLM & KROUT & KMEM
    RES --> CORE & KFSM & KFETCH
    ST --> CORE & KFM & KPATH
    ART --> CORE
    SET -.->|"Onda 4B"| KLLM & KROUT

    ST --> MD & DB
    KG --> DB
    KSQL --> RDB
    KMEM --> EXP
```

> **Wiring restante (Onda 4C):** `chieko-settings`, `chieko graph`/`article` (CLI) e `/api/v1/graph/*` (`chieko-web`) já estão implementados e testados; faltam na Onda 4C os subcomandos `chieko models`/`settings schema`/`--byok`, `CHIEKO_MEMORY_EXPORT_DIR` em `chieko-mcp-harness` e `thought_signature`/`thinking` no `kit-llm`.

### 1.2 Fluxo de uma pesquisa durável (modo harness + `Effect::ExportMemory`)

```mermaid
sequenceDiagram
    participant H as Harness (LLM do usuário)
    participant S as chieko-harness-server (kit-mcp / rmcp 3.13)
    participant D as HarnessDriver (chieko-executor)
    participant F as ResearchMachine (chieko-research / kit-fsm)
    participant L as kit-fsm-sqlite v2 (fsm_events + fsm_snapshots)
    participant V as VaultPersister (chieko-store)
    participant E as MemoryExportSink (kit-memory-export)

    H->>S: research_start(query)
    S->>D: start(query, now)
    D->>F: reduce(Idle, Event::Started{at})
    F-->>D: (Searching, [Effect::Search])
    D->>L: append(Started)
    S-->>H: run_id + task Search (task_id determinístico)

    H->>S: research_submit(run_id, task_id, resultados)
    S->>D: submit(...)
    D->>F: reduce(state, Event::SearchResult / LlmOutput)
    F-->>D: (state', [Effect::Fetch | CallLlm | Persist])
    D->>L: append(event)
    Note over D,L: Fetch roda localmente (kit-web-fetch SSRF guard);<br/>Search e CallLlm voltam ao harness (ou rodam via ByokRunner + kit-router/kit-llm)

    D->>V: Effect::Persist (UUIDv5, Markdown + FTS5)
    V-->>D: ok
    D->>F: reduce(Persisting, Event::Persisted{at})
    F-->>D: (Persisting, [Effect::ExportMemory(ExportOp)])
    D->>L: append(Persisted{at})

    D->>E: Effect::ExportMemory (Noop default / BundleMemoryExporter off-thread)
    E-->>D: ExportReport (OKF v0.3 / SKILL.md / Brief)
    D->>F: reduce(Persisting, Event::MemoryExported)
    F-->>D: (Done, [])
    D->>L: append(MemoryExported)
    S-->>H: Done (relatório persistido; falha de export é não-fatal após retries)
    Note over L,D: Replay / reinício = reler fsm_events + fsm_snapshots sem repetir rede, LLM ou Persist
```

### 1.3 Grafo de dependências entre crates (2 camadas)

```mermaid
flowchart LR
    subgraph KitLayer["Camada Kit (kit-* · sem dependência de chieko-*)"]
        kpath["kit-safe-path"]
        kfm["kit-frontmatter"]
        kfetch["kit-web-fetch"]
        kmcp["kit-mcp (rmcp 3.13)"]
        kfsm["kit-fsm"]
        kfsmsql["kit-fsm-sqlite (v2)"]
        kllm["kit-llm (+ ModelLister)"]
        krouter["kit-router"]
        kmem["kit-memory-export"]
        kfsm --> kfsmsql
        kfetch --> kllm
    end

    subgraph DomainLayer["Camada Domínio (chieko-*)"]
        core["chieko-core"]
        store["chieko-store"]
        research["chieko-research"]
        executor["chieko-executor"]
        graph["chieko-knowledge-graph"]
        article["chieko-article-generator"]
        settings["chieko-settings"]
    end

    subgraph BinLayer["8 Binários"]
        mcpk["chieko-mcp-knowledge"]
        mcpr["chieko-mcp-research"]
        mcpw["chieko-mcp-web-search"]
        mcpf["chieko-mcp-filesystem"]
        mcpo["chieko-mcp-obsidian"]
        mcph["chieko-mcp-harness"]
        cli["chieko-cli"]
        web["chieko-web"]
    end

    kpath & kfm & core --> store
    kfsm & kfetch & core --> research
    core --> article
    research & store & kfsmsql & kllm & krouter & kmem --> executor
    kllm & krouter --> settings

    kmcp & store --> mcpk
    kmcp & research & store --> mcpr
    kmcp & kfetch --> mcpw
    kmcp & kpath --> mcpf
    kmcp & kpath --> mcpo
    kmcp & executor & kfsmsql --> mcph

    store & research & graph & article & kmem --> cli
    store & graph --> web

    settings -.->|"Onda 4C"| cli
```

> **Nota:** `chieko-knowledge-graph` compartilha o DDL SQLite (`graph_entities`/`graph_edges`) com `chieko-store` sem depender dele em tempo de compilação; `chieko-core` foi removido das suas dependências na Onda 3.

---

## 2. Validação das pesquisas

Dois níveis de evidência — não os confunda:

- **Verificada contra fontes primárias** (ver [`validacao-das-pesquisas.md`](../research/validacao-das-pesquisas.md) e [`verificacao-fatos-externos.md`](../research/verificacao-fatos-externos.md), onde 14 fatos foram promovidos a ✅ na Onda 2 + probes ao vivo Gemini/OpenRouter/NIM na Onda 3).
- **Validada por consistência interna** (itens `🔶` remanescentes em `verificacao-fatos-externos.md`, como Restate/KCL/Dapr e clientes MCP de produção).

| # | Documento | Nível | Veredito | Observação para a migração |
|---|---|---|---|---|
| 1 | `Implementação do LDR em Rust.md` \[A\] | Fontes primárias | Conclusões OK; **números de margem sem fonte** | Não usar percentuais em decisão. Não usar `ressrf` nem `llm-observatory-sdk`. |
| 2 | `ldr-rust-fsm-byok-vs-tool-classificador.md` \[B\] | Fontes primárias | OK, corrigido (*rev.*) | Base da ADR-008 (FSM) e ADR-009 (modo tool). Nimble v3/v4 fora (licença não comercial). |
| 3 | `validacao-das-pesquisas.md` | — | Referência | `rmcp` 3.13 adotado; `backon` adotado em `kit-router`. |
| 4 | `durable-execution-restate.md` | Consistência + parcial | Coerente com \[B\] | Log próprio (`kit-fsm-sqlite` v2) + `chieko-executor`; Restate só adaptador futuro opcional. |
| 5 | `arquitetura-componentizada-k8s-kcl.md` | Consistência + parcial | Coerente | Adotar modelo KRM (`spec/status/conditions`), não infra K8s; KCL e WASM opcionais. |
| 6 | `memoria-exportavel-okf.md` | Fontes primárias (parcial) | Coerente | OKF pré-1.0 isolado em `kit-memory-export` (v0.3). |
| 7 | `llm-router-and-judge-rust.md` | Consistência | Coerente | `kit-router` puro + `RubricJudge` pointwise implementados; calibração humana pendente. |
| 8 | `llm-provider-compatibility-and-voice-roadmap.md` | Fontes primárias + probes ao vivo | Coerente | OpenAI-compat, Gemini e Anthropic implementados em `kit-llm` (+ `ModelLister`). Probes ao vivo 3/3 verdes (Gemini/OpenRouter/NIM); `thought_signature` pendente na Onda 4B. Voz fora da v1. |
| 9 | `strands-agents-avaliacao.md` | Consistência | Coerente com ADR-005 | Overkill no núcleo; fora dos crates de produção. |

**Checagens locais e probes confirmados:**
- Toolchain: `rustc 1.100.1` / `cargo 1.100.1` (Edition 2024).
- `rmcp` **3.13**: motor único em `kit-mcp` (validado contra spec MCP `2026-07-28` em fonte primária, `parity-tests`, `chieko-spikes` e teste real `echo` em `spike-kit`/`spike-rmcp`).
- Probes ao vivo `kit-llm`: Gemini (`gemini-3.5-flash-lite` + `GET /v1beta/models` via `x-goog-api-key`), OpenRouter e NVIDIA NIM 3/3 verdes.

**Contradições históricas resolvidas:**
1. Handoff 10 ("nada executado") → superado: workspace de 26 crates com Fases 0–5 + Ondas 3, 4A e 4B integradas.
2. ADR-001 R4 ("manter Python/uv") → emendado via **ADR-007 `Accepted`**.
3. Fase 6 no escopo inicial (`D7 = sim`) → crates e maior parte do wiring local concluídos; arremate final na Onda 4C.
4. Modo A2 (assinatura de consumidor Anthropic/Google em app de terceiros) → **fora** por compliance.

---

## 3. Tabela de ADRs (estado pós-Onda 4B)

**ADR-000, ADR-007, ADR-010, ADR-011, ADR-012 e ADR-013** estão **`Accepted`**; **ADR-008, ADR-009 e ADR-014–016** (além de **ADR-001–006**) seguem como **`Proposed`** em [`docs/adr/`](../adr/README.md) até o fechamento da Onda 4C e validação ponta a ponta com LLM real.

| ADR | Título | Status | Decisão & estado real (2026-12-10) | Grill Me / ponto-chave |
|---|---|---|---|---|
| **007** | Reescrever a plataforma em Rust | **Accepted** | Strangler por crate em `crates/` (emenda ADR-001 R4/C4). 26 crates ativos. | Entrega zero-dependency (`cargo-dist`), rigor do compilador, deep research em Rust (D6). |
| **008** | Núcleo sans-IO (FSM pura + efeitos gravados) | Proposed | **Implementado** em `kit-fsm` + `chieko-research` (`ResearchMachine`, `Effect::ExportMemory`) + `chieko-executor`. | Complexidade inicial paga por replay determinístico e retomada pós-queda. |
| **009** | Modo LLM: tool-first (`harness`), BYOK em seguida | Proposed | **Implementado** em `chieko-mcp-harness` (`research_start/next/submit`) + `ByokRunner`; CLI `--byok` na Onda 4C. | MCP Sampling descontinuado; modo A2 viola termos. |
| **010** | Event log e execução durável | **Accepted** | **Implementado e endurecido** em `kit-fsm-sqlite` v2 (`fsm_events`, `fsm_snapshots`, compactação monotônica, fail-closed `user_version`). | 42 testes + 1 doctest + multiprocesso; `ENOSPC` real permanece como limitação documentada. |
| **011** | Storage e contrato de dados | **Accepted** | **Implementado e verificado** em `chieko-store` + `kit-frontmatter` (Markdown verdade, SQLite WAL/FTS5, `reindex`, equivalência semântica `FMT-1`/`FMT-2`). | Interoperabilidade bidirecional Python ↔ Rust verificada em `parity-tests`. |
| **012** | Topologia de binários e SDK MCP | **Accepted** | **Implementado e limpo**: 8 binários separados por domínio + bundle único via `cargo-dist` (D3+D6); `rmcp` 3.13 é o **único motor** no `kit-mcp` (`legacy_engine` removido na Onda 4A); `safe_join` único. | Dual-era (`initialize` + `server/discover` `2026-07-28`); Streamable-HTTP + OAuth entra na Phase 6 Hosted após app funcional local. |
| **013** | Segurança por padrão | **Accepted** | **Implementado** (`safe_join`, escritas atômicas + `MAX_READ_BYTES`/`MAX_WRITE_BYTES`, SSRF guard com DNS pinning em `kit-web-fetch` e `kit-llm`, `HostGuard`, `CHIEKO_WEB_TOKEN` obrigatório fora de loopback, `CHIEKO_READ_ONLY=1`, hotfix 0.8 no legado). | Mudanças documentadas em `CHANGELOG-vs-python.md`. |
| **014** | Provedores LLM, roteador e judge | Proposed | **Implementado** em `kit-llm` (OpenAI-compat, Gemini, Anthropic + `ModelLister`) e `kit-router` (`RoutePolicy` + `RubricJudge`). | `thought_signature`/`thinking` e calibração humana do `RubricJudge` pendentes na Onda 4C. |
| **015** | Memória exportável e componentização | Proposed | **Implementado** em `kit-memory-export` (OKF v0.3 / `SKILL.md` / Brief), `chieko memory` CLI e `Effect::ExportMemory` / `BundleMemoryExporter`. | OKF pré-1.0 isolado em exportador; wiring de `CHIEKO_MEMORY_EXPORT_DIR`/hooks no harness na Onda 4C. |
| **016** | Descoberta de modelos, seleção e settings em camadas | Proposed | **Passos 1, 2 e 5 prontos**: `ModelLister` em `kit-llm`, `crates/settings` (`chieko-settings`, 60 testes) e [`docs/settings.md`](../settings.md); faltam CLI `chieko models`/`settings schema`/`--byok` + `ByokProvider` (Onda 4C). | Regras fail-closed bloqueiam `llm.providers` em `./.chieko/settings.json` (anti-exfiltração). |

**Ordem de aceite restante:** 003, 008, 009, 014, 015 e 016 após concluir a Onda 4C + validação ponta a ponta com LLM real.

---

## 4. Plano e status por fase

Detalhe histórico por componente em [`handoff-10`](handoff-10-migration-plan.md).

| Fase | Status (2026-12-10) | Entrega | Gate de saída / Pendências |
|---|---|---|---|
| **0** | ✅ Concluída | Golden corpus (48 casos), spikes `rmcp`/YAML, hotfix 🔴 no Python (0.8), `ADR-007/010/011/012/013` *Accepted*, verificação de fatos externos (14 ✅) | Baseline verde; `FINDING-1/2` fechados como `FMT-1/2`; `FINDING-3b` fechado (`3a` aceito/ignorado) |
| **1** | ✅ Concluída | `chieko-core` + `chieko-store` (+ `reindex`) + `kit-frontmatter` + `kit-safe-path` | Interoperabilidade bidirecional Python ↔ Rust verificada em `parity-tests` |
| **2** | ✅ Concluída | `kit-web-fetch` + `chieko-research` (paridade + SSRF guard) | Snapshots byte a byte; RE-1/7/8/10/12 corrigidos |
| **3** | ✅ Concluída | `kit-mcp` (sobre `rmcp` 3.13, sem `legacy_engine`) + 6 servidores MCP (incluindo hardening atômico/stdio em `filesystem`/`obsidian` + smoke `scripts/check-mcp-client-smoke.sh`) | `tools/list` idêntico; stdout limpo; traversal e `read_only` testados |
| **4–5** | ✅ Concluída | `chieko-cli` (`knowledge`, `research`, `reindex`, `memory`, `graph`, `article`) e `chieko-web` (`axum`, `HostGuard`, `CHIEKO_WEB_TOKEN`, `/api/v1/graph/*`) | Paridade CLI/Web verde em `parity-tests` |
| **6 (local)** | 🚧 Onda 4B concluída · Onda 4C restante | **Feito (Ondas 3 + 4A + 4B):** `kit-fsm`, `kit-fsm-sqlite` v2, `kit-llm` + `ModelLister`, `kit-router`, `kit-memory-export`, `Effect::ExportMemory`, `chieko-executor`, `chieko-settings` + `docs/settings.md`, `chieko-knowledge-graph` (+ CLI/Web), `chieko-article-generator` (+ CLI). **Falta (Onda 4C):** CLI `chieko models`/`settings schema`/`--byok` + `ByokProvider`, `CHIEKO_MEMORY_EXPORT_DIR`/hooks em `chieko-mcp-harness`, `thought_signature`/`thinking` no `kit-llm`, validação e2e com LLM real | Fechar Onda 4C + validação ponta a ponta + promover ADR-003/008/009/014–016 para `Accepted` |
| **6 (Hosted)** | 📋 Gatilho pós-app local | `AuthProvider` fail-closed + `rmcp` `transport-streamable-http-server` + OAuth2/OIDC ([`ROADMAP.md`](../../ROADMAP.md)) | Iniciar somente **após finalizar e validar o app funcional local** |
| **7** | 📋 Aguardando validação total | Corte: `git rm -r .legacy-python`, remover `crates/spikes`, CI só Rust, empacotamento zero-dependency via `cargo-dist` ([`dist-release-checklist.md`](dist-release-checklist.md)) | Somente **após validar tudo** (ver §6) |

---

## 5. Decisões do dono (respondidas em 2026-12-09 / reconciliadas em 2026-12-10)

| # | Pergunta | Decisão |
|---|---|---|
| D1 | Big-bang ou strangler? | **strangler** |
| D2 | Mesmo repo? | **sim**, `crates/` |
| D3 | Um binário por servidor? | **sim** — reconciliado com D6 em 2026-12-10: manter 8 binários separados por domínio + empacotar entrega única via `cargo-dist` (`ADR-012 Accepted`) |
| D4 | SDK MCP | **`rmcp` 3.13** adotado como motor único por trás de `kit-mcp` (`ADR-012 Accepted`; `legacy_engine` removido na Onda 4A) |
| D6 | Motivação e critérios de sucesso | Registrada na ADR-007: entrega em bundle único zero-dependency (`cargo-dist`), mínimo de falhas pela rigidez do compilador Rust, ausência de deep research em Rust |
| D7 | Fase 6 local (FSM/log/router/memória/settings) entra na primeira release Rust? | **sim** |
| D8 | Fazer o hotfix 🔴 no Python agora? | **sim** (concluído na tarefa 0.8) |

---

## 6. Legado Python

- **Onde está:** [`.legacy-python/`](../../.legacy-python/) (`packages/ mcp/ apps/ tests/ workflows/ pyproject.toml uv.lock`), movido com `git mv` (histórico preservado).
- **CI atual:** `.github/workflows/ci.yml` e `.pre-commit-config.yaml` já foram atualizados na Rodada 2 (`a2c9739`) para apontar para `.legacy-python/` (`pytest` 64 + 6 budget passam; `ruff`/`mypy` falham por dívida pré-existente). `.github/workflows/rust.yml` cobre o workspace Rust.
- **Para que serve:** oráculo do golden corpus (`tests/golden/`) e dos testes cruzados de paridade (`crates/parity-tests`).
- **Quando apagar (regra confirmada 2026-12-10):** o corte final ocorre **somente após validar tudo** — quando **todos** os critérios forem verdade: (1) Fases 1–5 + núcleo local de Phase 6 (`D7 = sim`, Onda 4B, ADR-008–010, 014–016) concluídos e validados em ponta a ponta; (2) golden corpus e paridade passando em Rust; (3) clientes MCP reais configurados e validados nos binários Rust; (4) CI Rust verde como único pipeline. Só então: `git rm -r .legacy-python` (Fase 7).
