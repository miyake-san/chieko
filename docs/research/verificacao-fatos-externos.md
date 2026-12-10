# Verificação dos fatos externos (docs 4–9) e do protocolo MCP

> **Data:** 2026-12-09 · **Tarefa:** C (verificação) · **Escopo:** `durable-execution-restate.md`,
> `arquitetura-componentizada-k8s-kcl.md`, `memoria-exportavel-okf.md`, `llm-router-and-judge-rust.md`,
> `llm-provider-compatibility-and-voice-roadmap.md`, `strands-agents-avaliacao.md` + perguntas sobre MCP/`rmcp` para o `kit-mcp`.
> **Não edita** nenhum doc existente; as correções abaixo são sugestões para integração posterior.

## 0. Método e limites (leia antes das tabelas)

- **Único canal usado:** a ferramenta de busca web. Ela devolve um **resumo sintetizado** com citações cujos links são
  *redirects* opacos; mostra apenas o **domínio** da fonte (ex.: `modelcontextprotocol.io`, `crates.io`, `docs.rs`,
  `github.com`, `docs.restate.dev`). **Não abri as páginas primárias.** A coluna *Evidência* traz, por isso, o **domínio
  citado** + o **trecho do resumo** + a **URL canônica provável** (marcada *URL canônica, não aberta*). Tratei isso como
  evidência de segunda mão sobre fonte primária.
- **Rede do sandbox bloqueada:** `curl` a `modelcontextprotocol.io` → HTTP 403; `cargo info`/`cargo search` falharam por
  TLS/registry. Não contornei. A única consulta direta ao crates.io foi a de uma sessão anterior no mesmo dia
  (`cargo search rmcp` → `3.13.0`, 12:18), registrada no `MEMORY.md`/doc 00.
- **Legenda de vereditos:** ✅ confirmado (resumo cita domínio primário **e** bate com a afirmação) · ☑️ parcial
  (direção certa, detalhe divergente ou só fonte secundária) · ❌ refutado/desatualizado · 🔶 não consegui verificar (motivo
  indicado). **Nada sem fonte foi marcado ✅.** Como as páginas não foram abertas, ✅ aqui significa "confirmado por busca
  com fonte primária citada", **não** "lido na fonte".
- **Atualização (rodada 2, 2026-12-09):** as fontes prioritárias das ADRs 010/014/015 foram **abertas diretamente** (ver
  **§6**). Onde a §6 contradiz uma linha das tabelas acima, **vale a §6**. As tabelas originais foram mantidas como
  histórico da rodada 1 (só busca).
- Datas de acesso: todas **2026-12-09**. Datas de publicação: as que o resumo informa; se ausente, "n/d".

---

## 1. Achados que mudam decisões (resumo)

| # | Achado | Impacto |
|---|---|---|
| F1 | ❌ **A revisão mais recente do MCP é `2026-07-28`**, não `2025-11-25`. Ela **remove** `initialize`/`initialized` e sessões; versão vai em `_meta` por requisição; `server/discover` é obrigatório; erro `-32022` para versão não suportada. O doc do router cita `2025-11-25` como transporte vigente. | Alto para `kit-mcp` (hoje só handshake legado). Ver §4. |
| F2 | ☑️ `rmcp` 3.x: o piso `≥ 3.12` do doc [B] está certo; a versão atual é **≥ 3.12.1** (busca) / **3.13.0** (cargo search anterior). MSRV 1.88, edition 2024 → **compatível com `rustc 1.100.1`**. Implementa `2026-07-28` + `2025-11-25`. | Reabre a decisão "transporte MCP próprio vs `rmcp`" (spike 0.5). |
| F3 | 🔶 **KCL:** o doc afirma `v0.13.4 (08/12/2026)` e `kcl export --target=rust` desde a `v0.13.3`; a busca só confirma `v0.13.3` como a última estável e liga o `export --target=rust` ao ciclo até a `v0.13.4`. Conflito não resolvido. | Baixo (KCL é opcional). |
| F4 | ✅ Restate: licença BSL 1.1 (Change Date 4 anos, Apache-2.0), memória padrão, retenção 24 h, retry padrão, `restate-sdk 0.13.0` (28/10/2026, MIT) — **confirmados**. | A recomendação "log próprio, Restate opcional" **se mantém**. |
| F5 | ☑️ OKF v0.3: datas (12/06, jul, 18/11/2026), duas quebras, repositório migrado para a org `open-knowledge-format` — confirmados. O resumo trata `okf` (crate) como `0.3.x/0.4.x`; o doc diz `0.3.0` de 24/11. O **SOKF/Elastic-2.0 não foi confirmado** (a busca o tratou como "variante" sem fonte). | Mantém "isolar em exportador"; manter o aviso do homônimo como 🔶. |

---

## 2. Tabelas por documento

### 2.1 `durable-execution-restate.md` (prioridade alta)

| # | Afirmação (citação curta) | Veredito | Evidência (domínio citado · trecho · URL canônica) | Correção sugerida |
|---|---|---|---|---|
| R1 | "última estável é a **v1.8.1** (2026-10-21)" | ☑️ | github.com: série v1.8, "v1.8.1 / v1.8.1-hotfix", imagem `restate:1.8.1`. https://github.com/restatedev/restate/releases *(URL canônica, não aberta)*. A **data 21/10** não apareceu. | Manter v1.8.1; marcar a data como 🔶 e citar também o *hotfix*. |
| R2 | "v1.8.2-rc.2 saiu em 2026-12-08" | 🔶 | Nenhum resultado menciona 1.8.2-rc.2. Requer abrir a página de releases. | Remover ou reverificar. |
| R3 | "`restate-sdk` **0.13.0** (2026-10-28), **MIT**" | ✅ | docs.rs/crates.io/github.com: "0.13.0 … October 28, 2026 … License MIT". https://crates.io/crates/restate-sdk | — |
| R4 | README do SDK: "in active development, and might break across releases" | 🔶 | Não consultado o texto do README. | — |
| R5 | "**Servidor: BSL 1.1**, vira Apache 2.0 **4 anos após cada release**"; Additional Use Grant proíbe só "Public Restate Platform Service" | ✅ | github.com (`LICENSE`): "Change Date: 4 years after release; Change License: Apache License, Version 2.0; … not use it to run a *Public Restate Platform Service*". https://raw.githubusercontent.com/restatedev/restate/main/LICENSE | — |
| R6 | Memória padrão: RocksDB 2 GiB, query engine 1 GiB, cache Bifrost 250 MiB, invoker 1,5 GiB | ✅ | restate.dev (server/memory): "RocksDB 2 GiB (`rocksdb-total-memory-size`); Invoker 1.5 GiB (`worker.invoker.memory-limit`); Query Engine 1 GiB; Bifrost record cache 250 MiB". https://docs.restate.dev/server/memory | — |
| R7 | "reserva de **1,5 a 4,75 GiB**" | ☑️ | A soma dos quatro itens de R6 é **4,75 GiB** (2+1+0,25+1,5), coerente; o **1,5 GiB "para dev"** não foi confirmado. | Explicar a soma; marcar o piso de dev como 🔶. |
| R8 | Journal, idempotência e workflow retidos **24 h** por padrão | ✅ | restate.dev (configuration): `default-journal-retention = "24h"`, `default-idempotency-retention = "24h"`. https://docs.restate.dev/services/configuration | — |
| R9 | Retry padrão: exponencial a partir de 50 ms, até **70** tentativas, depois `pause` | ✅ | restate.dev: `initial-interval = "50ms"`, `max-attempts = 70`, `on-max-attempts = "pause"`. Nota: o resumo cita `max-interval = 60s` como "recomendado/default" — não está no doc. | Opcional: acrescentar `max-interval`. |
| R10 | "UI em `:9070`, introspecção SQL (`sys_invocation`…), Scarf, `DO_NOT_TRACK=1`" | 🔶 | Não pesquisado. | — |
| R11 | "**Temporal** Rust SDK GA em **04/09/2026** (`temporalio-sdk` 1.4.0)" | ☑️ | temporal.io: "reached GA on September 4, 2026". A versão **1.4.0** não foi confirmada. https://temporal.io/blog/build-durable-applications-rust-temporal-rust-sdk-now-generally-available | Manter a data; versão 🔶. |
| R12 | Duroxide "0.2.1, preview"; DBOS Rust "0.6.0, só Postgres"; Golem BSL 1.1; Inngest "servidor SSPL, sem SDK Rust" | 🔶 | Não pesquisados nesta rodada (prioridade menor; não alimentam a decisão, que é pelo log próprio). | Reverificar se o comparativo for publicado. |
| R13 | "Restate sem exemplo de IA em Rust; sem streaming dentro de `ctx.run`" | 🔶 | Não pesquisado. | — |

**Conclusão do doc:** a recomendação (log SQLite/Postgres próprio + `EffectRuntime`; Restate adaptador opcional) **segue sustentada** pelos
itens verificados (R5–R9: servidor separado, 4,75 GiB, retenção 24 h, BSL).

### 2.2 `arquitetura-componentizada-k8s-kcl.md` (prioridade alta)

| # | Afirmação | Veredito | Evidência | Correção sugerida |
|---|---|---|---|---|
| K1 | KCL "CNCF Sandbox desde 20/09/2023" | ☑️ | cncf.io: KCL é projeto **Sandbox**. A **data** não foi confirmada. https://www.cncf.io/projects/kcl/ | Data 🔶. |
| K2 | KCL "**v0.13.4 (08/12/2026)**, ~2,5k estrelas" | 🔶 | kcl-lang.io/github.com: "latest stable patch release within this series is **v0.13.3**". Não encontrei a v0.13.4 nem a data; estrelas não pesquisadas. https://github.com/kcl-lang/kcl/releases | Conflito: reverificar a página de releases antes de citar 0.13.4. |
| K3 | "`kcl export --target=rust` surgiu na **v0.13.3**" | ☑️/🔶 | github.com (PR `#2228`): a busca liga o recurso ao ciclo "leading up to **v0.13.4**". Pode ser 0.13.3 ou 0.13.4. | Dizer "v0.13.x"; reverificar. |
| K4 | `kube` **5.3.0**, CNCF Sandbox | ✅ | docs.rs/github.com: "kube 5.3.0 … k8s-openapi 0.29.0 … CNCF Sandbox". https://docs.rs/kube/5.3.0/kube/ | — |
| K5 | Precedente **Dapr**: "the same definitions work outside Kubernetes" (self-hosted lê os mesmos YAMLs) | ✅ | docs.dapr.io: mesmo schema (`apiVersion/kind/metadata/spec`) em K8s e self-hosted; `dapr run` lê `./components`. https://docs.dapr.io/reference/resource-specs/component-schema/ | A citação literal entre aspas **não** foi verificada; parafrasear. |
| K6 | "**WASI 0.3.0 saiu em 11/06/2026** com async nativo (`stream<T>`, `future<T>`); **0.3.1 em 11/08/2026**" | ☑️ | wasi.dev: 0.3.0 = 11/06/2026 ✅; 0.3.1 = "**agosto de 2026**" (dia 11 não confirmado). | Dia 11/08 → 🔶. |
| K7 | "MSRV inconsistente (1.83, 1.84 e 1.91 na v0.13.0)" (crates de WASM/KCL) | 🔶 | Não pesquisado. | — |
| K8 | Convenções `spec/status/conditions` do K8s | 🔶 | Convenção bem conhecida; **não** reverificada aqui contra `api-conventions.md`. | — |

### 2.3 `memoria-exportavel-okf.md` (prioridade alta)

| # | Afirmação | Veredito | Evidência | Correção sugerida |
|---|---|---|---|---|
| O1 | OKF "lançado pelo Google Cloud: **v0.1 em 12/06/2026**, v0.2 em **24/07/2026**, **v0.3 em 18/11/2026**" | ☑️ | google.com/okf.md: v0.1 **12/06/2026** ✅; v0.2 "julho de 2026" (dia 24 🔶); v0.3 **18/11/2026** ✅. https://cloud.google.com/blog/products/data-analytics/introducing-okf-v0-3 | Dia 24/07 → 🔶. |
| O2 | Licença **Apache-2.0** | ☑️ | O resumo cita "licensing support (e.g., Apache-2.0)" no bundle, e `okf` crate Apache-2.0; a licença **da spec/repositório** não foi lida. | Confirmar no `LICENSE` do repositório. |
| O3 | Repositório/SPEC em `open-knowledge-format/open-knowledge-format` (`SPEC.md`) | ✅ | github.com: "standalone org … development moved from legacy GoogleCloudPlatform repository; `SPEC.md` in root". https://github.com/open-knowledge-format/open-knowledge-format | Acrescentar: o repositório antigo está **depreciado**. |
| O4 | "A v0.3 já trouxe **duas quebras**" (caminho relativo ao arquivo; tiers só com verificações correntes) | ✅ | google.com/openknowledgeformat.com: (1) paths "relative to containing file" (fallback para `okf_version: "0.2"`); (2) "only current verifications (at/after `generated.at`) count". | Acrescentar quebra menor: `tags` escalar deve ser lista YAML. |
| O5 | Tiers: **unverified / machine-confirmed / human-reviewed** | ✅ | google.com: "trust signals (`unverified`, `machine-confirmed`, `human-reviewed`)". | — |
| O6 | Único campo obrigatório / `index.md` com `okf_version: "0.3"` | ☑️ | Busca: o **único campo obrigatório de um conceito é `type`**; bundles com `README.md`/`AGENTS.md` sem `type` são ignorados. O doc não menciona `type` como obrigatório. | **Conferir o exemplo do doc (§8):** todo conceito deve ter `type`. |
| O7 | Crate Rust **`okf` 0.3.0**, Apache-2.0, de **24/11/2026**: `validate [--fix]`, `lint`, `new`, `index` | ☑️ | crates.io: `okf` "0.3.x / 0.4.x", Apache-2.0, comandos `validate`, `lint`, `inspect`, `index`, `graph`, `format`, `diff`. Versão/data exatas 🔶. | Dizer "≥ 0.3"; reverificar versão e se existe `new`/`--fix`. |
| O8 | Plugins oficiais `okf-consume` (e `okf-generate`) para Claude Code/Codex | ☑️ | google.com: "official agent skills (`okf-generate` and `okf-consume`) aligned with Agent Skills". A afirmação "plugin para Claude Code **e Codex**" não confirmada. | Citar os dois skills; "Claude Code/Codex" → 🔶. |
| O9 | **SOKF** (Superdev Open Knowledge Format) 0.3.0, **Elastic-2.0**, `docs.rs/sokf` | 🔶 | A busca **não encontrou** o crate; tratou-o como "variante genérica". Não confirmado nem refutado. | Manter o aviso como 🔶 até abrir `docs.rs/crate/sokf`. |
| O10 | "O **Cursor virou Grok Build** (dez/2026)" | 🔶 | Não pesquisado. Afirmação de produto de alto risco de erro. | Reverificar ou remover. |

### 2.4 `llm-provider-compatibility-and-voice-roadmap.md` (prioridade alta)

| # | Afirmação | Veredito | Evidência | Correção sugerida |
|---|---|---|---|---|
| P1 | Gemini Interactions: `POST …/v1beta/interactions`, `input`, `previous_interaction_id`, `steps`, SSE `interaction.*`/`step.*`/`[DONE]`; header `x-goog-api-key` | ✅ | google.com (ai.google.dev): `POST /v1beta/interactions`, `previous_interaction_id`, `steps`, eventos `interaction.created`, `step.start/delta/stop`, `[DONE]`. https://ai.google.dev/gemini-api/docs/interactions | — |
| P2 | Anthropic: structured output via `output_config.format` `type: json_schema` | ✅ | claude.com: "`output_config.format` with `type: "json_schema"`", objetos exigem `additionalProperties: false`. | Acrescentar a exigência de `additionalProperties:false`. |
| P3 | Anthropic "não oferece modelo próprio de embeddings" | ✅ | claude.com (docs de embeddings): recomenda **Voyage AI**. | — |
| P4 | Anthropic `x-api-key` + `anthropic-version`; `/v1/messages`, `/count_tokens` | 🔶 | Não pesquisado nesta rodada. | — |
| P5 | OpenRouter: `/chat/completions`, `/responses`, `/embeddings`, `/audio/speech`, `/audio/transcriptions` sob `https://openrouter.ai/api/v1` | ✅ | openrouter.ai: todos os cinco endpoints listados; Bearer. https://openrouter.ai/docs/api_reference/overview | — |
| P6 | NVIDIA NIM `https://integrate.api.nvidia.com/v1`; tools/JSON schema **dependem do modelo** | ✅ | nvidia.com/ai-sdk.dev: endpoint confirmado; "model support varies significantly". | — |
| P7 | xAI: base `api.x.ai/v1`; STT/TTS; realtime com diferenças frente ao OpenAI | ☑️ | grok.com/x.ai: `https://api.x.ai/v1` (+ regional `us.api.x.ai`), STT `/v1/audio/transcriptions` e WebSocket `wss://api.x.ai/v1/stt`, TTS `POST /v1/tts` (**não** `/audio/speech`), realtime `wss://…/v1/realtime`. O doc cita `docs.grok.com`; o domínio citado pela busca é `grok.com`/`x.ai`. | Documentar que TTS da xAI é `/v1/tts` (não compatível com OpenAI); atualizar o host dos links. |
| P8 | OpenAI: `POST /responses`, `/chat/completions`, `/audio/*`; `Authorization: Bearer` | 🔶 | Não pesquisado (alta estabilidade; baixa prioridade). | — |
| P9 | OpenCode `@opencode/ai/providers/openai-compatible`, `settings.baseURL` | 🔶 | Não pesquisado. Nome de pacote é detalhe frágil. | Reverificar antes de gerar config. |
| P10 | Licenças locais: whisper.cpp MIT; sherpa-onnx Apache-2.0; Piper original MIT/arquivado; `piper1-gpl` GPL-3.0+ | 🔶 | Não pesquisado (voz está fora do escopo inicial). | — |
| P11 | **Preços/limites de provedores** | 🔶 | O doc **não** afirma valores numéricos de preço/limite (só diz que "podem mudar"); nada a verificar. | — |

### 2.5 `llm-router-and-judge-rust.md`

| # | Afirmação | Veredito | Evidência | Correção sugerida |
|---|---|---|---|---|
| L1 | MCP transports: "mensagens delimitadas por newline; stdout não pode conter outra coisa" — link para `…/specification/**2025-11-25**/basic/transports` | ❌/☑️ | modelcontextprotocol.io: a revisão **vigente é `2026-07-28`**. A regra de stdio citada vale para o legado; o link aponta para uma revisão **anterior**. | Trocar para a revisão `2026-07-28` (ou dizer "legado ≤ 2025-11-25"). |
| L2 | LiteLLM: `latency-based`, `cost-based`, `usage-based` routing; cooldown; fallbacks | ✅ | litellm.ai: as três estratégias + `simple-shuffle`/`least-busy`; cooldown por `allowed_fails`; fallbacks entre grupos. | — |
| L3 | "`litellm-router-core` … núcleo que decide retries, fallbacks, seleção e estado; workspace Rust no repositório" | ✅ | litellm.ai (core/host): núcleo puro, não faz rede, `Host` executa. https://docs.litellm.ai/docs/router/learn/core_and_hosts | O padrão **core puro + host** valida o desenho `RoutePolicy` pura. |
| L4 | TensorZero: Track-and-Stop, GLRT, limites `epsilon`/`delta`; gateway em Rust | ✅ | tensorzero.com: "Track-and-Stop … anytime-valid GLRT … ε/δ". | Observação: o doc diz "a implementação publicada era em Rust" (pretérito); a busca indica que **é** Rust. |
| L5 | vLLM Semantic Router: decisão pode selecionar modelo ou estratégia multi-modelo (MoM) | ✅ | vllm.ai/vllm-sr.ai/github.com: "up to 9 signals … Mixture-of-Models". | — |
| L6 | `rig-evals`: `Dataset`, `Experiment`, `Target`, `Evaluator`, `LlmJudge`, JSON/JUnit/Markdown; "release v0.44" | ☑️ | docs.rs: `Dataset`, `Experiment`, `Target`, evaluators, `judge`, sinks JUnit/OTel. **"v0.44"** e "Markdown" não confirmados. | Versão 🔶. |
| L7 | Vieses de judge (posição, verbosidade, auto-preferência) | 🔶 | Literatura acadêmica; não revisada. | — |
| L8 | Papers/benchmarks de router (RouteLLM, FrugalGPT etc., se citados) | 🔶 | Não pesquisados. | — |

### 2.6 `strands-agents-avaliacao.md`

| # | Afirmação | Veredito | Evidência | Correção sugerida |
|---|---|---|---|---|
| S1 | Rust SDK `strands-agents`: **v0.1.0 developer preview**, requer **Rust 1.96+** | ✅ | crates.io/github.com: "developer preview (v0.1.0 / subsequent early iterations) … MSRV 1.96 (rust-toolchain.toml)". https://crates.io/crates/strands-agents | Dizer "0.1.x" (o resumo admite iterações posteriores). **Nota:** 1.96 ≤ 1.100.1, então o MSRV **não é impeditivo** localmente. |
| S2 | Python `strands-agents` "**v1.69.0** em dez/2026", Python ≥ 3.10 | ☑️ | piwheels.org/pypi.org: "latest ≈ 1.69". Fonte da versão é **piwheels** (secundária); `≥ 3.10` não confirmado. https://pypi.org/project/strands-agents/ | Reverificar no PyPI. |
| S3 | "`v1.0.0` em jul/2025" | 🔶 | Não pesquisado. | — |
| S4 | Licença **Apache-2.0**, mantido pela AWS (`github.com/strands-agents`) | 🔶 | Não consultado neste ciclo. | — |
| S5 | Crates `strands`, `strands-harness` | 🔶 | Só `strands-agents` apareceu. | — |

**Conclusão do doc:** o veredito "overkill no núcleo" é uma **inferência de design** e depende apenas de S1/S2 — que se sustentam.

---

## 3. O que **não** foi verificado (resumo)

R2, R4, R10, R12, R13 · K7, K8 · O9, O10 · P4, P8–P11 · L7, L8 · S3–S5 · K2/K3 (conflito) · datas exatas marcadas ☑️ acima.
Motivo geral: o canal de busca não retornou a informação, ou a prioridade era menor; o sandbox bloqueou acesso direto.

---

## 4. Seção kit-mcp: revisões do MCP e `rmcp`

> Fonte: busca web (domínio `modelcontextprotocol.io` + `github.com`), 2026-12-09. **Páginas da spec não abertas.**

### 4.1 Revisões existentes e negociação de `protocolVersion`

**Revisões (formato `YYYY-MM-DD`, data da última mudança incompatível):**

| Revisão | Situação (busca) | Mudanças-chave |
|---|---|---|
| `2024-11-05` | legado | versão inicial |
| `2025-03-26` | legado | OAuth 2.1; Streamable HTTP; batching JSON-RPC (temporário); annotations de tools |
| `2025-06-18` | legado | **remove batching**; structured tool output; elicitation; resource links |
| `2025-11-25` | estável anterior | OIDC discovery; icons; tasks experimentais; sampling com tools |
| **`2026-07-28`** | **mais recente / vigente** | **sem `initialize`/sessões**; versão e capacidades em `_meta` a cada requisição (HTTP: `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`); **`server/discover` obrigatório**; MRTR; Tasks viram extensão; erro **`-32022` `UnsupportedProtocolVersionError`** com lista `supported` |

**Regras de negociação (legado, ≤ 2025-11-25) — `initialize`:**
1. O cliente envia `initialize` com `protocolVersion` (idealmente a mais recente que suporta).
2. Se o servidor suporta essa versão, **MUST** responder com a **mesma**. Senão, **MUST** responder com **outra versão que suporta** (de preferência a mais recente dele).
3. Se o cliente não suporta a versão devolvida, **SHOULD** desconectar.

**Regra nova (`2026-07-28`):** sem handshake; cada requisição traz a versão; versão não suportada → erro `-32022` por requisição.

**Coexistência em stdio (busca, resumo de guia de migração):** SDKs modernos podem **sondar** o servidor stdio antes do handshake e, se a sonda falhar/expirar, **recuam para `initialize`**. O guia manda servidores **manterem os handlers legados** e **implementarem `server/discover`**. Há relato de servidores strict que **encerram o processo** ao receber método desconhecido antes do `initialize`.

> Verdade verificada ☑️ (consistente entre três resumos, fonte primária citada) — mas os **detalhes de stdio** (sonda, recuo) vêm de resumo e merecem leitura da página de transports antes de implementar. 🔶

### 4.2 `2024-11-05`, `2025-03-26` e `2025-06-18` ainda são aceitáveis em servidor stdio?

- **Sim, para um servidor que só expõe tools por stdio.** Nenhum resultado indica remoção ou "unsupported" para essas revisões; todas aparecem como **legado**, ainda atendidas por `initialize`. A spec **exige** responder com a versão pedida **se** o servidor a suporta — então aceitá-las é o que mantém clientes antigos funcionando.
- **Diferenças que importam a um servidor de tools:** `2025-03-26` pode enviar **batch** JSON-RPC (removido em `2025-06-18`); `structuredContent`/`outputSchema` só existem a partir de `2025-06-18`. Um servidor que ecoa a versão pedida deve **não** emitir recursos de revisões mais novas para clientes antigos.
- **Recomendação para o `kit-mcp`** *(inferência de design 💭, não fato)*:
  1. Manter `initialize` aceitando `{2024-11-05, 2025-03-26, 2025-06-18, 2025-11-25}` e **ecoar a versão pedida quando suportada**; senão responder com a mais nova que suporta.
  2. **Não encerrar o processo** em método desconhecido antes do `initialize`: responder JSON-RPC `-32601` (evita o problema da sonda).
  3. Planejar `server/discover` + leitura de `_meta` (`2026-07-28`) como **dual-era**, mesmo que após o spike 0.5.
  4. Se for tratar batching de `2025-03-26`, responder com array; caso contrário, rejeitar explicitamente.
- **Não verificado 🔶:** qual `protocolVersion` Claude Desktop, VS Code/Copilot e Cursor enviam hoje. A busca só trouxe descrições genéricas; precisa de teste real (spike 0.5).

### 4.3 `rmcp`: versão atual e compatibilidade com Rust 1.100.1

| Item | Resultado | Veredito |
|---|---|---|
| Versão atual | **≥ 3.12.1** segundo o resumo (crates.io); **`3.13.0`** segundo `cargo search rmcp` (sessão anterior, hoje 12:18, direto no registry). Divergência provável por *cache/atraso* do resumo. | ☑️ — usar **3.13.0** como referência local; reconfirmar |
| MSRV | `rust-version = "1.88"`, **edition 2024** | ✅ (github.com via busca) |
| Compatível com `rustc 1.100.1`? | **Sim**: 1.88 ≤ 1.100.1 e o workspace já usa edition 2024. Nenhuma feature exige versão superior. | ✅ |
| Features para servidor stdio | `server` + `macros` (default) + **`transport-io`** (stdio). Logs em **stderr** (nunca stdout). | ✅ (docs.rs via busca) |
| Protocolo | Implementa **`2026-07-28`** e mantém compatibilidade com **`2025-11-25`**. | ☑️ (README, resumo) |
| Suporte a `2024-11-05`/`2025-03-26`/`2025-06-18` | **não confirmado** — o resumo só cita `2025-11-25` como retrocompatível. | 🔶 |

**Implicação:** adotar `rmcp` pode **perder clientes que só falam revisões antigas**, se ele não as suportar. Antes de trocar o transporte próprio (`kit-mcp`), o spike 0.5 deve testar `initialize` com cada uma das quatro revisões legadas contra `rmcp` 3.13.

**Dependência:** nenhuma foi adicionada ao workspace nem a crates (tarefa só de documentação).

---

## 5. Correções sugeridas aos docs (para integração posterior)

1. `llm-router-and-judge-rust.md` §6: trocar o link `2025-11-25/basic/transports` pela revisão `2026-07-28` ou anotar "(legado)". **(F1)**
2. `ldr-rust-fsm-byok-vs-tool-classificador.md` (doc [B]): reavaliar a premissa de MRTR/`Tasks` à luz de `2026-07-28` (Tasks agora é **extensão**; MRTR está no core). *(derivado; não verificado no doc [B])*
3. `arquitetura-componentizada-k8s-kcl.md`: reverificar `v0.13.4`/data/`export --target=rust` (K2–K3).
4. `memoria-exportavel-okf.md`: incluir `type` obrigatório (O6); marcar SOKF/Cursor→Grok Build como 🔶 (O9–O10); versão do crate `okf` "≥ 0.3".
5. `llm-provider-compatibility-and-voice-roadmap.md`: anotar TTS da xAI = `/v1/tts` (P7).
6. `durable-execution-restate.md`: marcar R1 (data), R2 (rc.2) como 🔶; manter o restante.
7. `strands-agents-avaliacao.md`: "0.1.x" em vez de "0.1.0"; PyPI via fonte primária (S1–S2).
8. `MEMORY.md`/ADR de MCP: registrar que a revisão atual do MCP é `2026-07-28` e que `kit-mcp` ainda não a implementa.

---

## 6. Rodada 2 — leitura direta das fontes primárias (2026-12-09)

### 6.1 Método e limites desta rodada

- **Canal:** o `curl` do shell foi **negado pelas permissões** do ambiente (mensagem: *"Permission to use Bash with
  command curl … has been denied"* — bloqueio de permissão, não de rede). As páginas foram abertas com a ferramenta
  **WebFetch** (via subagentes), que devolve uma **extração feita por modelo**, não os bytes brutos, e **trunca** páginas
  grandes (~40 mil caracteres literais; o resto vira resumo). Por isso, aqui **✅ = o texto literal estava visível no
  trecho lido e confirma a afirmação**. Citações abaixo são desse trecho literal; o que veio só de resumo está marcado
  *[resumo]* e **não** foi promovido. Os subagentes relataram casos em que o resumo da ferramenta contradizia o texto
  literal (KCL, Restate, Anthropic): nesses casos usei o literal.
- Nenhuma credencial foi lida ou enviada; só URLs públicas.
- Data de acesso de tudo: **2026-12-09**.

### 6.2 Promovidos a ✅ (texto literal lido na fonte)

| # | Afirmação (linha original) | URL exata lida | Evidência literal |
|---|---|---|---|
| O3/O6 | SPEC em `open-knowledge-format/open-knowledge-format`; v0.3; **`type` é o único campo obrigatório** | `https://raw.githubusercontent.com/open-knowledge-format/open-knowledge-format/main/SPEC.md` (HTTP 200, 53.700 car.; 39.900 literais) | "**Version 0.3**"; §4.1 "`type` is the only key that is always required. A concept that has only `type` is fully conformant (§11)."; exemplo "okf_version: "0.3"" |
| O5 | Tiers unverified / machine-confirmed / human-reviewed | idem, §5.3 | "No current event ⇒ **unverified**." · "Current events from non-`human:` actors only ⇒ **machine-confirmed**." · "A current event from a `human:<id>` actor ⇒ **human-reviewed**." |
| O2 | Licença **Apache-2.0** | `https://raw.githubusercontent.com/open-knowledge-format/open-knowledge-format/main/LICENSE.md` (HTTP 200) | "Apache License / Version 2.0, January 2004". **Nota:** `…/main/LICENSE` dá **404** (o arquivo se chama `LICENSE.md`). |
| O7 | Crate `okf` **0.3.0**, Apache-2.0, de 24/11/2026 | `https://crates.io/api/v1/crates/okf` (HTTP 200, JSON) | `max_version: "0.3.0"`; `0.3.0 / 2026-11-24T12:34:46Z / Apache-2.0`; anteriores `0.2.7` (2026-09-04) … `0.2.3`; descrição: "…the `okf` CLI (validate, lint, inspect, index, graph, format, diff)…" |
| O9 | **SOKF** (Superdev Open Knowledge Format), Elastic-2.0, existe em `docs.rs/sokf` | `https://crates.io/api/v1/crates/sokf` e `https://docs.rs/crate/sokf/latest` (HTTP 200 ambos) | crate `sokf`, `max_version "0.11.0"`, licença da versão "Elastic-2.0", criado 2026-10-15, repo `github.com/six5536/sokf`; descrição "validates knowledge stores in the Superdev Open Knowledge Format (SOKF)… **Unstable**"; docs.rs: "sokf-0.11.0 is not a library" e README "released under the Elastic License 2.0" |
| K2 | KCL **v0.13.4** (08/12/2026), ~2,5k estrelas | `https://api.github.com/repos/kcl-lang/kcl/releases?per_page=8`, `https://github.com/kcl-lang/kcl/releases`, `https://github.com/kcl-lang/kcl` (HTTP 200) | `v0.13.4`: `prerelease false`, `published_at "2026-12-08T13:12:19Z"`, "Latest"; `v0.13.3`: `published_at "2026-11-17T08:41:18Z"`; página do repo: "2.5k stars" |
| K3 | `kcl export --target=rust` surgiu na **v0.13.3** | `https://github.com/kcl-lang/kcl/releases` | notas da v0.13.3: "feat: Export subcommand [--target=rust] by @mihaigalos in #2228" (também `--target=python/golang/java/typescript`). As notas da v0.13.4 **não** mencionam export. A string literal "kcl export" não aparece; o texto é "Export subcommand". |
| R2 | `v1.8.2-rc.2` em 08/12/2026 | `https://api.github.com/repos/restatedev/restate/releases?per_page=10` e `https://github.com/restatedev/restate/releases` | `tag_name "v1.8.2-rc.2"`, `published_at "2026-12-08T22:55:09Z"`, `prerelease true`; página: "08 Dec 22:55", "Pre-release" |
| R5 | Servidor **BSL 1.1**, Change Date 4 anos, Change License Apache-2.0 | `https://raw.githubusercontent.com/restatedev/restate/main/LICENSE` (HTTP 200) | "Business Source License 1.1" · "Change Date: 4 years after release" · "Change License: Apache License, Version 2.0" (o *Additional Use Grant* não foi lido) |
| P1 (parte) | Gemini Interactions: `POST /v1beta/interactions`, `previous_interaction_id`, `x-goog-api-key` | `https://aistudio.google.com/docs/interactions-overview` (HTTP 200, 19.598 car., sem truncamento) | `curl -X POST "https://generativelanguage.googleapis.com/v1beta/interactions"`; `"previous_interaction_id": "PREVIOUS_INTERACTION_ID"`; `-H "x-goog-api-key: $GEMINI_API_KEY"` |
| P2 (parte) | Anthropic: structured output em `output_config.format` com `type: "json_schema"` | `https://platform.claude.com/docs/en/build-with-claude/structured-outputs` (HTTP 200 após 301 de `docs.anthropic.com/en/docs/build-with-claude/structured-outputs`) | "The request carries the schema in `output_config.format` with `type: "json_schema"`."; cURL com `"output_config": {"format": {"type": "json_schema", "schema": {…}}}` |
| P4 (parte) | Anthropic `POST /v1/messages`; `anthropic-version`; `x-api-key` | `https://platform.claude.com/docs/en/api/messages` (200 após 301 de `docs.anthropic.com/en/api/messages`) e a página de structured outputs | "**POST** `/v1/messages`"; seção Headers lista `anthropic-version` (**optional string**, "The version of the Claude API you want to use."), `anthropic-user-profile-id`, `anthropic-workspace-id`; cURL da outra página: `-H "x-api-key: $ANTHROPIC_API_KEY"` e `-H "anthropic-version: 2026-10-21"` |
| P8 (parte) | OpenAI: `POST /responses` e `POST /chat/completions` | `https://developers.openai.com/api/reference/resources/responses/methods/create` e `…/resources/chat` (200 após 301 de `platform.openai.com/docs/api-reference/…`) | "**post** `/responses`" ("Creates a model response.") e "**post** `/chat/completions`" |

### 6.3 Achados que **corrigem** os docs

1. **Gemini:** `ai.google.dev/gemini-api/docs/interactions` agora responde **301** para
   `aistudio.google.com/docs/interactions-overview`; links do doc de provedores ficam desatualizados. A página nova **não**
   menciona SSE nem os eventos `interaction.*`/`step.*`/`[DONE]` citados na linha P1 (cita tipos de *step*:
   `model_output`, `function_call`, `function_result`, `user_input`) → a parte de eventos SSE **volta a 🔶**. O exemplo da
   página usa o modelo `gemini-4-hydrogen`.
2. **SOKF (O9):** existe, mas a versão é **0.11.0** (instável, binário, não biblioteca), não "0.3.0" como o doc afirma;
   corrigir a versão e o aviso do homônimo (o `okf` e o `sokf` são projetos **diferentes**).
3. **Crate `okf` (O7):** o repositório do crate é **`github.com/W4G1/okf`** (terceiro), **não** a organização
   `open-knowledge-format` nem o Google; a versão/data/licença batem. O doc deve dizer "implementação de terceiros".
   Os comandos citados pela descrição não incluem `new` nem `--fix` (a descrição não prova ausência; não verificado no CLI).
4. **KCL (F3/K2/K3):** o conflito da rodada 1 está **resolvido a favor do doc original** (v0.13.4 existe;
   `--target=rust` entrou na v0.13.3).
5. **Restate (R2):** `v1.8.2-rc.2` existe (08/12/2026). Ver também §6.4 sobre `v1.8.1`.
6. **Hosts movidos:** `docs.anthropic.com` → `platform.claude.com` (301); `platform.openai.com/docs/api-reference` →
   `developers.openai.com/api/reference` (301). Atualizar os links nos docs.
7. **Anthropic:** na referência `Messages`, `anthropic-version` aparece como **opcional**; a rodada 1 (P4) a dava como
   requerida. O valor de exemplo `2026-10-21` vem da página de structured outputs, não da referência.

### 6.4 Mantidos em 🔶/☑️ (não confirmados literalmente)

| Item | Por que não foi promovido |
|---|---|
| R1 — `v1.8.1` (2026-10-21) e "Latest" | A tag `v1.8.1` **aparece** no índice da página de releases (também `v1.8.1-hotfix.2` em 02/11 e `-hotfix.3` em 20/11, `v1.7.14` em 22/10), mas a **data** da `v1.8.1` e o selo "Latest" só vieram em resumo da ferramenta. |
| O1 — v0.2 em 24/07/2026 e v0.3 em 18/11/2026; "lançado pelo Google Cloud" | As páginas do blog do Google não foram abertas nesta rodada. (A SPEC confirma "Version 0.3", sem datas.) |
| O3 (parcial) — repositório antigo `GoogleCloudPlatform` **depreciado** | A página do repo novo **não** traz esse texto ("No description, website, or topics provided."; README: "primarily about the Open Knowledge Format"). O repo antigo não foi aberto. |
| O4 — "tags escalar deve ser lista YAML" como quebra da v0.3 | A SPEC diz em §4.1 "`tags`: A YAML list of short strings…" (template `tags: [<tag>, …]  # Optional`), mas **não achei** no trecho literal uma sentença de "MUST" nem o registro da quebra (a parte final da SPEC, ~13,8 mil car., veio só em resumo). |
| O8, O10 | Não pesquisados. |
| P1 — eventos SSE `interaction.*`/`step.*`/`[DONE]` | Ausentes da página nova (ver §6.3). |
| P2 — `additionalProperties: false` **obrigatório** | O literal mostra `"additionalProperties": false` dentro de um exemplo cURL; a **regra** ("deve ser false") só veio em resumo. |
| P8 — URL completa `https://api.openai.com/v1/…` e `Authorization: Bearer` | Não estavam no texto literal lido (só nos resumos). Os **caminhos** `/responses` e `/chat/completions` estão ✅. |
| Demais linhas (R4, R10, R12, R13, K1, K7, K8, O9 "variantes", P3, P5–P7, P9–P11, L*, S*) | Fora do escopo desta rodada; seguem como na rodada 1. |

### 6.5 Contagem

Promovidos a ✅ nesta rodada: **14 itens** (O2, O3/O6, O5, O7, O9, K2, K3, R2, R5 e as partes citadas de P1, P2, P4, P8).
Mantidos 🔶/☑️ após tentativa direta: R1 (data/Latest), O1, O3 (depreciação), O4, P1 (SSE), P2 (regra), P8 (URL completa/auth).
Ressalva geral: leitura via WebFetch (extração por modelo), não bytes brutos.

---

## 7. Verificações empíricas via API ao vivo (`kit-llm` `live_probe.rs`, 2026-12-10)

Testes de fumaça executados diretamente contra os endpoints reais com as chaves disponíveis no `.env` (`GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `NVIDIA_API_KEY`; sem chaves Anthropic/OpenAI/xAI configuradas):

| Item | Afirmação / Questão | Veredito | Evidência empírica (2026-12-10) |
|---|---|---|---|
| **P1 (SSE + `temperature`)** | Gemini Interactions SSE (`interaction.*` / deltas) e `generation_config.temperature` | ✅ (em `gemini-3.5-flash-lite`) | `POST /v1beta/interactions` com `x-goog-api-key` + `temperature: 0.0` → HTTP 200 (`"PONG"`); SSE emitiu `interaction.status_update`, `TextDelta("hello")`, `Usage`, término com `Stop`. |
| **P1 (`Step[]` multi-turno)** | Histórico stateless `Step[]` em `POST /v1beta/interactions` | ☑️ (ressalva Gemini 3.x) | O servidor aceitou a estrutura até a posição 2 (`default_api:get_status`), mas exigiu `thought_signature` em `functionCall` (**HTTP 400**: *"Function call is missing a thought_signature in functionCall parts"*). Para tool loop Gemini 3.x, capturar `thought_signature` ou usar `previous_interaction_id`. |
| **ADR-016 (Gemini `/v1beta/models`)** | Header `x-goog-api-key` aceito na listagem de modelos | ✅ | `GET /v1beta/models?pageSize=100` com header `x-goog-api-key` → **200 OK** (`68` modelos; campos `name`, `displayName`, `supportedGenerationMethods`, `inputTokenLimit`, `outputTokenLimit`, `version`…). Nota: `gemini-2.5-flash`/`lite` retornaram 404 para novos usuários recomendando `gemini-3.5-flash-lite`. |
| **P5 + ADR-016 (OpenRouter)** | `GET /api/v1/models` e `ChatCompletions` | ✅ | `GET https://openrouter.ai/api/v1/models` → **200 OK** (`438` modelos; `pricing` como strings `"prompt"`/`"completion"` em USD/token + `top_provider`). Chat `complete` e `stream` OK em modelo `:free`. |
| **P6 + ADR-016 (NVIDIA NIM hospedado)** | `GET https://integrate.api.nvidia.com/v1/models` + `stream_options.include_usage` | ✅ | `GET /v1/models` com Bearer → **200 OK** (`33` modelos; `id`, `object`, `owned_by`, `created`). Chat `complete` e `stream` com `stream_usage=true` OK (`Usage` + `Completed(Stop)`). |
