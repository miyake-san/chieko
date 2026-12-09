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
