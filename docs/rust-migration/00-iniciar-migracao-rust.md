# Chieko → Rust: documento de início da migração

> **Data:** 2026-12-09 · **Status:** Proposto (aguardando aceite do dono)
> **Base:** [`docs/research/`](../research/README.md) (9 documentos) + [`docs/rust-migration/`](README.md) (handoffs 01–10).
> **Código Python legado:** movido para [`.legacy-python/`](../../.legacy-python/) (temporário; ver §6).

Ordem deste documento: **(1) arquitetura** → (2) validação das pesquisas → (3) propostas de ADR → (4) plano → (5) decisões abertas → (6) legado.

---

## 1. Arquitetura-alvo (Rust)

### 1.1 Visão de contêineres

Princípio central (confirmado em todas as pesquisas): **núcleo sans-IO**. Uma máquina de estados pura
(`reduce(state, event) -> (state, [Effect])`) nunca faz I/O; um `EffectRuntime` executa os efeitos e grava
o resultado num **event log**; o replay lê o log em vez de chamar o mundo externo.

```mermaid
flowchart TB
    subgraph Clients["Clientes"]
        H["Harness MCP<br/>Claude Code / Copilot / Cursor"]
        U["Usuário (terminal)"]
        W["Navegador / API"]
    end

    subgraph Bins["Binários (crates bin)"]
        MCPK["chieko-knowledge-server"]
        MCPR["chieko-research-server"]
        MCPW["chieko-web-search-server"]
        MCPF["chieko-filesystem-server"]
        MCPO["chieko-obsidian-server"]
        CLI["chieko (CLI)"]
        WEB["chieko-web (axum, 127.0.0.1)"]
    end

    subgraph Adapters["Adaptadores (I/O)"]
        MCPC["chieko-mcp-common<br/>rmcp stdio, ToolRegistry, safe_join"]
        FETCH["chieko-web-fetch<br/>reqwest + scraper, SSRF guard, teto de bytes"]
        LLM["chieko-llm<br/>porta LlmProvider: OpenAI-compat, Gemini, Anthropic"]
        RT["EffectRuntime<br/>executa efeitos, grava no log"]
    end

    subgraph Pure["Núcleo puro (sem I/O)"]
        FSM["chieko-research<br/>FSM / reducer, CitationTracker, ReportGenerator"]
        ROUTE["RoutePolicy + RubricJudge<br/>(funções puras)"]
        MEM["Projeção de memória<br/>project + render"]
        CORE["chieko-core<br/>modelos serde, config, erros"]
    end

    subgraph Store["Persistência (contrato de dados)"]
        ST["chieko-store<br/>DDL, migrações, FTS5, reindex"]
        MD[("Vault Markdown<br/>verdade")]
        DB[("SQLite WAL<br/>índice + event log")]
    end

    subgraph Export["Exportadores (plugáveis)"]
        OKF["OKF v0.3"]
        SKILL["Agent Skill SKILL.md"]
        BRIEF["Brief SessionStart"]
    end

    H -->|stdio JSON-RPC| MCPK & MCPR & MCPW & MCPF & MCPO
    U --> CLI
    W --> WEB
    MCPK & MCPR & MCPW & MCPF & MCPO --> MCPC
    MCPC --> FSM
    CLI --> FSM
    WEB --> FSM
    MCPW --> FETCH
    FSM -->|"Effect"| RT
    RT --> LLM
    RT --> FETCH
    RT --> ST
    FSM --- ROUTE
    FSM --- CORE
    RT -->|"EffectResult"| FSM
    ST --> MD
    ST --> DB
    RT --> DB
    DB --> MEM
    MEM --> OKF & SKILL & BRIEF
```

### 1.2 Fluxo de uma iteração de pesquisa (modo tool / harness)

```mermaid
sequenceDiagram
    participant H as Harness (LLM do usuário)
    participant S as MCP research-server
    participant F as FSM (puro)
    participant R as EffectRuntime
    participant L as Event log (SQLite)
    H->>S: research_next(session)
    S->>F: reduce(state, Event)
    F-->>S: (state', Effects)
    S->>R: executa Effects (fetch, store, route)
    R->>L: append(Effect + EffectResult)
    R-->>S: resultados
    S-->>H: próxima instrução / pergunta ao LLM
    H->>S: research_submit(session, saída do LLM)
    S->>F: reduce(state', Event::LlmOutput)
    F-->>S: (state'', [ExportMemory])
    S->>R: ExportMemory
    R->>L: append
    Note over L,R: Replay = reler o log, sem rede nem LLM
```

### 1.3 Grafo de dependências entre crates

```mermaid
flowchart LR
    core --> store
    core --> research
    core --> llm
    core --> webfetch["web-fetch"]
    store --> research
    webfetch --> research
    llm --> research
    research --> mcpcommon["mcp-common"]
    mcpcommon --> mcpk["mcp-knowledge"]
    mcpcommon --> mcpr["mcp-research"]
    mcpcommon --> mcpw["mcp-web-search"]
    mcpcommon --> mcpf["mcp-filesystem"]
    mcpcommon --> mcpo["mcp-obsidian"]
    webfetch --> mcpw
    store --> mcpk
    research --> mcpr
    research --> cli
    research --> web
    research -.fase tardia.-> article
    store -.fase tardia.-> graph
```

Regra: **só portar com consumidor**. `article` e `graph` ficam fora da primeira release (handoffs 04/06).

---

## 2. Validação das pesquisas

Dois níveis de evidência — não os confunda:

- **Verificada contra fontes primárias** (por verificadores adversariais, ver [`validacao-das-pesquisas.md`](../research/validacao-das-pesquisas.md)).
- **Validada só por consistência interna** (leitura cruzada de recomendações e checagens locais). Fatos externos **não** re-checados nesta sessão.


| #   | Documento                                          | Nível            | Veredito                                       | Observação para a migração                                                                                            |
| --- | -------------------------------------------------- | ---------------- | ---------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| 1   | `Implementação do LDR em Rust.md` \[A\]            | Fontes primárias | Conclusões OK; **números de margem sem fonte** | Não usar percentuais em decisão. Não usar `ressrf` nem `llm-observatory-sdk`. Não editado.                            |
| 2   | `ldr-rust-fsm-byok-vs-tool-classificador.md` \[B\] | Fontes primárias | OK, corrigido (*rev.*)                         | Base da ADR-008 (FSM) e ADR-009 (modo tool). Nimble v3/v4 fora (licença não comercial).                               |
| 3   | `validacao-das-pesquisas.md`                       | —                | Referência                                     | Fixar `rmcp` ≥ 3.12, `sqlcipher-src` ≥ 420, `backon` no lugar de `backoff`.                                           |
| 4   | `durable-execution-restate.md`                     | Consistência     | Coerente com \[B\]                             | Log próprio + `EffectRuntime`; Restate só como adaptador opcional. **Versões/datas do Restate não re-checadas.**      |
| 5   | `arquitetura-componentizada-k8s-kcl.md`            | Consistência     | Coerente                                       | Adotar modelo KRM (`spec/status/conditions`), não infra K8s; KCL e WASM opcionais. Precedente Dapr não re-checado.    |
| 6   | `memoria-exportavel-okf.md`                        | Consistência     | Coerente                                       | OKF é **pré-1.0** (v0.3 teve 2 quebras): isolar em exportador, fixar versão. Cuidado com homônimo SOKF (Elastic-2.0). |
| 7   | `llm-router-and-judge-rust.md`                     | Consistência     | Coerente                                       | Router puro + judge por fases; adiar bandit/pairwise.                                                                 |
| 8   | `llm-provider-compatibility-and-voice-roadmap.md`  | Consistência     | Coerente                                       | 2 adapters primeiro (OpenAI-compat + Gemini), depois Anthropic. Voz fora do escopo inicial.                           |
| 9   | `strands-agents-avaliacao.md`                      | Consistência     | Coerente com ADR-005                           | Overkill no núcleo; no máximo `examples/`.                                                                            |


**Checagens locais feitas hoje:** toolchain `rustc 1.100.1` / `cargo 1.100.1` presentes (fecha a tarefa 0.1 do handoff 10);
`cargo search rmcp` retorna **3.13.0** (compatível com o piso ≥ 3.12; maturidade ainda depende do spike 0.5).

**Contradições entre documentos encontradas:**

1. O handoff 10 diz "nada foi executado / toolchain não verificado" → **superado** pelo item acima.
2. ADR-001 R4 ("manter Python/uv") **contradiz** a decisão de migrar → resolver via ADR-007 + emenda.
3. O handoff 10 foca na paridade de *servidores MCP*; as pesquisas novas (FSM, log, router, memória) adicionam um **núcleo novo** que não existe no Python. Por decisão do dono (**D7 = `sim`**), a Fase 6 entra na **primeira release Rust**, mas separada em crates próprios e condicionada ao aceite de ADR-008..010/014/015 para conter o risco de escopo (R6).
4. O modo A2 (assinatura de consumidor em app de terceiros) é inviável para Anthropic/Google; **fica fora** do desenho.

**Lacuna a fechar antes da ADR-008/010:** re-checar contra fontes primárias os fatos externos dos documentos 4–9 (versões de crates, licenças, specs OKF/MCP). Tratar como tarefa 0.9.

---

## 3. Propostas de ADR

**007** e **012** estão **`Accepted`** (emenda ADR-001 R4/C4 ativa e `rmcp` 3.13 adotado no `kit-mcp`); **008 a 011** e **013 a 016** estão escritas como **`Proposed`** em [`docs/adr/`](../adr/) (008–010 e 014–016 entram na primeira release Rust por D7 = `sim`).


| ADR     | Título                                                                                | Decisão proposta                                                                                                       | Alternativas                                                                            | Grill Me (ponto mais duro)                                                                                                                                                                                                    |
| ------- | ------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **007** | Reescrever a plataforma em Rust                                                       | **B — strangler** por crate/servidor, mesmo repo, `crates/` (**Accepted**)                                             | A big-bang · C manter Python e endurecer (linha de base honesta) · D núcleo Rust + PyO3 | Carga é I/O-bound: ganho de CPU é pequeno. **Motivação registrada (D6):** entrega em bundle zero-dependency, mínimo de falhas via rigidez do compilador Rust, ausência de deep research em Rust. Emenda ADR-001 R4/C4.     |
| **008** | Núcleo sans-IO (FSM pura + efeitos gravados)                                          | `reduce` puro + `EffectRuntime` + replay                                                                               | loop agêntico estilo ReAct · framework (Strands) · workflow engine externo              | Complexidade inicial maior; só vale se replay/reprodutibilidade forem usados de fato.                                                                                                                                         |
| **009** | Modo de operação LLM: tool-first (`research_next`/`research_submit`), BYOK em seguida | Tool para harness como fase 1; BYOK via porta `LlmProvider`                                                            | BYOK primeiro · assinatura de app (A2) · MCP Sampling                                   | Sampling descontinuado; A2 viola termos. O Tasks do Claude Code é só otimização.                                                                                                                                              |
| **010** | Event log e execução durável                                                          | Log SQLite (depois Postgres) + `EffectRuntime`; Restate como adaptador opcional                                        | Restate padrão · Temporal · DBOS/Duroxide/Golem                                         | Um log próprio é código a manter; exige migrações e compactação.                                                                                                                                                              |
| **011** | Storage e contrato de dados                                                           | Markdown = verdade; SQLite WAL = índice + log; DDL só aditivo; `reindex` obrigatório; parser YAML tolerante            | SQLite como verdade · Postgres · vector DB dedicado                                     | YAML diverge entre bibliotecas → golden + teste cruzado nos dois sentidos (FMT-1/FMT-2 aceitos).                                                                                                                            |
| **012** | Topologia de binários e SDK MCP (**Accepted**)                                        | 1 binário por servidor (8 no total) + `cargo-dist` (reconciliado D3+D6); dual-era (`rmcp` 3.13 atrás de `kit-mcp`); `safe_join` único | binário único com subcomandos · `kit-mcp` legado · `rmcp` direto                        | `rmcp` 3.13 adotado; clientes reais testados com `echo` (`spike-kit`/`spike-rmcp`); HTTP+OAuth entra em Phase 6 após app funcional local.                                                                                     |
| **013** | Segurança por padrão                                                                  | `safe_join`, bind `127.0.0.1` + auth, SSRF guard, teto de bytes, modo somente-leitura                                  | paridade bug-a-bug · só no Rust · Rust + hotfix Python agora                            | Corrigir muda comportamento: registrar changelog (`CHANGELOG-vs-python.md`); hotfix Python (0.8) decidido.                                                                                                                    |
| **014** | Provedores LLM, roteador e judge                                                      | Contrato interno + 2 adapters (OpenAI-compat, Gemini), depois Anthropic; `RoutePolicy` pura; judge pointwise           | roteador semântico desde o início · gateway externo · um provedor só                    | "OpenAI-compatible" não é especificação: declarar capacidades por provedor + fixtures.                                                                                                                                        |
| **015** | Memória exportável e componentização                                                  | Projeção pura do log → OKF v0.3 / Skill / Brief; recursos estilo KRM; KCL e WASM opcionais                             | memória só em Markdown · formato proprietário · K8s obrigatório                         | OKF pré-1.0; isolar em exportador e validar no CI.                                                                                                                                                                            |
| **016** | Descoberta de modelos, seleção e settings em camadas                                  | `kit-llm ModelLister` + `chieko-settings` (`settings.json` por camadas, `KeyRef { env }`, cache SQLite `models.db`)    | auto-load `.env` · gravar segredos em `settings.json` · catálogo hardcoded              | Regras fail-closed impedem que `workspace/.chieko/settings.json` redefina endpoints/`llm.providers` (anti-exfiltração).                                                                                                        |


**Ordem de aceite:** 007 → 012 → 011 → 013 (desbloqueiam Fases 1–5) · 008 → 009 → 010 → 014 → 015 → 016 (antes de fechar o app completo).

---

## 4. Plano em fases

Detalhe em [`handoff-10`](handoff-10-migration-plan.md). Ajustes após a validação:


| Fase    | Entrega                                                                                                                                                 | Gate de saída                                          |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| **0**   | Golden corpus (rodar o Python em `.legacy-python/`), spikes `rmcp` e YAML, ADR-007/011/012/013, **hotfix 🔴 no Python**, re-checar fatos externos (0.9) | Baseline verde; ADR-007 *Accepted*                     |
| **1**   | `core` + `store` (+ `reindex`)                                                                                                                          | Rust lê o golden; Python lê o que o Rust escreve       |
| **2**   | `web-fetch` + `research` (paridade)                                                                                                                     | Snapshots idênticos; RE-1/7/8/12 corrigidos            |
| **3**   | `mcp-common` + 5 servidores                                                                                                                             | `tools/list` idêntico; stdout limpo; traversal testado |
| **4–5** | CLI e Web (paralelas)                                                                                                                                   | Checklists do handoff 08                               |
| **6**   | Núcleo novo: FSM, log, `llm`, router/judge, settings/descoberta de modelos, memória (entra na 1ª release Rust por D7 = `sim`) | ADR-008..010, 014–016 aceitas                          |
| **7**   | Corte: remover `.legacy-python/`, CI só Rust, cargo-dist                                                                                                | Ver §6                                                 |


---

## 5. Decisões do dono (respondidas em 2026-12-09 / reconciliadas em 2026-12-10)


| #   | Pergunta                                                | Decisão                                                                                                              |
| --- | ------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| D1  | Big-bang ou strangler?                                  | strangler                                                                                                            |
| D2  | Mesmo repo?                                             | sim, `crates/`                                                                                                       |
| D3  | Um binário por servidor?                                | **sim** — reconciliado com D6 em 2026-12-10: manter 8 binários separados por domínio + empacotar entrega única via `cargo-dist` (`ADR-012`) |
| D4  | SDK MCP                                                 | `rmcp` adotado por trás de `kit-mcp` (`ADR-012 Accepted`)                                                            |
| D6  | Motivação e critérios de sucesso                        | registrada na ADR-007: entrega em bundle único zero-dependency (`cargo-dist`), mínimo de falhas pela rigidez do compilador Rust, ausência de deep research em Rust |
| D7  | Fase 6 (FSM/log/router) entra na primeira release Rust? | **sim**                                                                                                              |
| D8  | Fazer o hotfix 🔴 no Python agora?                      | **sim**                                                                                                              |


---

## 6. Legado Python

- **Onde está:** `.legacy-python/` (`packages/ mcp/ apps/ tests/ workflows/ pyproject.toml uv.lock`), movido com `git mv` (histórico preservado).
- **Para que serve:** oráculo do golden corpus e da paridade (testes cruzados).
- **Quando apagar (regra confirmada 2026-12-10):** o corte final ocorre **somente após validar tudo** — quando **todos** os critérios forem verdade: (1) Fases 1–5 + núcleo local de Phase 6 (`D7 = sim`, ADR-008..010, 014–016) concluídos e validados em ponta a ponta; (2) golden corpus e paridade passando em Rust; (3) clientes MCP configurados para os binários Rust e uso real validado; (4) CI Rust verde como único pipeline. Só então: `git rm -r .legacy-python` (Fase 7).
- **Estado atual quebrado de propósito:** CI (`.github/workflows/ci.yml`), `.pre-commit-config.yaml` e `CONTRIBUTING.md` ainda referenciam Python em caminhos antigos. Atualizar na Fase 0 (CI dual apontando para `.legacy-python/`) ou desligar.