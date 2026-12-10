# Relatório — `kit-llm` (ADR-014): estágio 1 (contrato + 2 adapters) e estágio 2 (Anthropic, SSRF, verificação primária)

Data: 2026-12-09 · Escopo editado: `crates/kit/llm/**` e este arquivo. Sem commit/push/stash/reset.

> **Estágio 2 (esta rodada)** está nas §§ 0, A–F. As §§ 1–7 descrevem o estágio 1 e foram mantidas,
> com notas onde o estágio 2 mudou algo. As pendências consolidadas estão na § 8.

## 0. Resumo do estágio 2 e probes ao vivo (2026-12-10)

| Item pedido | Estado |
|---|---|
| 1. `AnthropicAdapter` (`/v1/messages`, `x-api-key`, `anthropic-version`, `system` no topo, blocos `text`/`image`/`tool_use`/`tool_result`, `output_config.format` com `additionalProperties: false`, SSE) + fixtures + redação de `x-api-key` | ✅ feito, 10 testes de wire + 5 unitários |
| 2. Guarda SSRF em `EndpointPolicy`/`Transport` (reutiliza `kit_web_fetch::is_forbidden_ip`, opt-in de loopback, `.no_proxy()`, teste `127.0.0.1` vs privado) | ✅ feito, 9 testes unitários + 1 de integração |
| 3a. Conferir em fonte primária o contrato do Gemini Interactions | ✅ lido (parte por resumo, ver § C) e **adapter corrigido** em 5 pontos |
| 3b. Fixtures dedicadas `openrouter`/`nvidia_nim`/`xai` | ✅ 7 testes (`tests/presets_wire.rs`) |
| 3c. Testes de timeout / limite de corpo | ✅ 4 testes (`tests/limits_wire.rs`) |
| 4. Probes ao vivo (`tests/live_probe.rs`, `#[ignore]`) com chaves do `.env` | ✅ **Gemini, OpenRouter e NVIDIA NIM** executados com sucesso (2026-12-10); Anthropic, OpenAI e xAI sem chave configurada |

Gate (revalidado fora do sandbox em 2026-12-10): `fmt --check` ok · `clippy --all-targets -D warnings` ok · **87 testes de unidade/wire passam** + **3/3 probes em `live_probe.rs` passam** (`cargo test -p kit-llm --test live_probe -- --ignored`) · `check-kit-independence.sh` ok. Saídas reais na § E e § G.

## A. Arquivos do estágio 2

| Arquivo | Mudança |
|---|---|
| `Cargo.toml` | + `kit-web-fetch = { path = "../web-fetch" }` (só para `is_forbidden_ip`); descrição/keywords |
| `src/anthropic.rs` | **novo**: `AnthropicAdapter`, `ANTHROPIC_VERSION`, `DEFAULT_MAX_TOKENS`, `messages_body`, `parse_message`, `MessagesDecoder`, `find_open_object` |
| `src/http.rs` | guarda SSRF: `EndpointPolicy { allow_loopback, allow_private_hosts }`, `EndpointPolicy::loopback()`, `Reach`, `GuardedResolver` (DNS filtrado + pinning), `.no_proxy()`, `ProviderError::Blocked` via `downcast` da causa, `content-length` checado antes de ler, `with_default_header` (header público não-redigido) |
| `src/error.rs` | + `ProviderError::Blocked(String)` (não retryável) |
| `src/openai.rs` | + `OpenAiPreset` (`provider_id`, `base_url`, `config`) e `OpenAiWireAdapter::from_preset`; presets antigos delegam a ele |
| `src/gemini.rs` | Interactions corrigido pela fonte primária (§ C) |
| `src/lib.rs` | exports `AnthropicAdapter`, `ANTHROPIC_VERSION`, `OpenAiPreset` |
| `tests/common/mod.rs` | `Reply::head_delay`/`delayed()` (servidor lento no 1º byte) |
| `tests/anthropic_wire.rs` | **novo**, 10 testes |
| `tests/presets_wire.rs` | **novo**, 7 testes |
| `tests/limits_wire.rs` | **novo**, 5 testes |
| `tests/openai_wire.rs`, `tests/gemini_wire.rs` | opt-in de loopback; fixtures Interactions no formato documentado; +3 testes Gemini |

Efeito colateral fora do escopo: `Cargo.lock` ganhou 1 linha (dependência `kit-web-fetch` de `kit-llm`). Nenhum outro arquivo fora de `crates/kit/llm/**` foi tocado por mim; as outras modificações no `git status` (`kit-frontmatter`, `kit-mcp`, `tests/golden`, `MEMORY.md`, `ROADMAP.md`…) são dos agentes paralelos.

## B. Decisões do estágio 2

### B.1 Guarda SSRF (ADR-013 / ADR-014 R6)

- **Mesma tabela de faixas proibidas do `kit-web-fetch`**: `kit_web_fetch::is_forbidden_ip` (loopback, RFC 1918, link-local/`169.254.169.254`, CGNAT, ULA, multicast, reservados, IPv4 embutido em IPv6 — mapped/NAT64/6to4/Teredo). Custo: `kit-llm` passa a compilar `scraper` transitivamente (era isso ou duplicar a tabela; escolhi não divergir). O `GuardedResolver` do web-fetch é `pub(crate)`, então reimplementei o resolvedor (≈40 linhas) em `http.rs`.
- **Duas camadas**: host literal (IP) é barrado em `validate_base_url`; nome de domínio é barrado **na resolução DNS** (resolvedor instalado com `dns_resolver`). O `reqwest` conecta exatamente aos endereços devolvidos (pinning; sem segunda resolução → sem rebinding entre checagem e conexão). Fail-closed: nenhuma resposta permitida = erro.
- **Política por host da `base_url`** (`Reach`): `Public` (padrão: só `!is_forbidden_ip`), `Loopback` (host `localhost`/`*.localhost`/IP de loopback **com** `allow_loopback`: só aceita IPs de loopback na resolução), `Any` (host listado em `allow_private_hosts`, ex. NIM self-hosted em LAN).
- **Loopback agora exige opt-in** (`EndpointPolicy::loopback()`). **Mudança incompatível** com o estágio 1, onde `http://127.0.0.1` era aceito por padrão. Um domínio público que resolve para `127.0.0.1` é bloqueado mesmo com o opt-in.
- `allow_http_hosts` só libera HTTP sem TLS; **não** libera IP privado (teste: `http://10.0.0.5` com HTTP liberado continua bloqueado).
- **`.no_proxy()` sempre**: um proxy resolveria o nome por nós e esconderia o IP real; também resolve o problema registrado no `MEMORY.md` (proxy do sandbox devolvendo HTTP 400 em loopback). **Perda**: proxy corporativo não é suportado.
- Erro tipado `ProviderError::Blocked` (não retryável), reconhecido por `downcast_ref::<BlockedAddress>()` na cadeia de causas do `reqwest`; mensagens passam pela redação.

### B.2 `AnthropicAdapter`

- `POST {base}/messages`; preset `https://api.anthropic.com/v1` + `AuthScheme::Header("x-api-key")` (`AnthropicAdapter::preset_config`). Nunca envia `Authorization`.
- `anthropic-version`: padrão **`2026-10-21`** (`ANTHROPIC_VERSION`) — é o valor dos exemplos atuais da página de versionamento (lida hoje); o chamador pode fixar outro via `extra_headers` (teste com `2023-06-01`). O header é público (não entra na lista de redação).
- `system` = array de blocos `text` no topo (System e Developer, inclusive no meio do histórico — perda declarada). `Role::Tool` → `user`; turnos consecutivos do mesmo papel são fundidos (vários `tool_result` viram uma mensagem). Texto vazio é omitido (a API exige `minLength: 1`).
- `max_tokens` sempre enviado: `max_output_tokens` ou `with_default_max_tokens` (padrão 4096).
- Structured output: `output_config.format = {type: "json_schema", schema}` sem header beta (página: "beta headers are no longer required"). `find_open_object` percorre `properties`, `$defs`/`definitions`, `items`, `anyOf/allOf/oneOf`, `prefixItems` etc. e **recusa antes da rede** qualquer objeto sem `additionalProperties: false`, com o JSON Pointer do culpado. `OutputFormat::Json` (sem schema) → `Unsupported`. `strict` é ignorado (a saída é sempre restrita).
- `tool_choice`: `Auto→{type:auto}`, `None→{type:none}`, `Required→{type:any}`, `Tool→{type:tool,name}`.
- Streaming: `message_start` (id/modelo/usage), `content_block_start` por tipo (`text`, `tool_use` → índice de tool próprio, `thinking`), `content_block_delta` (`text_delta`, `input_json_delta.partial_json`, `thinking_delta` → `ReasoningDelta`, `signature_delta` **descartado**), `message_delta` (stop_reason + usage cumulativo — o último vence), `message_stop` → `Usage` + `Completed`; `ping` ignorado; `error` → `Provider{code: error.type}`; bloco desconhecido → `Other` sanitizado; sem `message_stop` → `Protocol`.
- `stop_reason`: `end_turn`/`stop_sequence`→Stop, `max_tokens`/`model_context_window_exceeded`→Length, `tool_use`→ToolCalls, `refusal`→ContentFilter, outros (`pause_turn`) → `Other`.
- HTTP: 429 + `retry-after` → `RateLimited`; **529** (`overloaded_error`) → `Server` retryável; `request-id` vira `provider_request_id`.
- **Perdas declaradas**: blocos `thinking` e assinaturas não voltam ao histórico (tool loop com *extended thinking* não suportado); áudio recusado; `tool_result` só texto; `total_tokens` não é calculado (a API não devolve); `cache_creation_input_tokens` não mapeado; `tool_result.status` (novo campo) não usado.

### B.3 Presets OpenAI-wire

`OpenAiPreset::{OpenAi, OpenRouter, NvidiaNim, Xai}` expõe a `HttpConfig` real do preset, então as fixtures usam a auth/headers do preset e só trocam a `base_url` pelo servidor local (antes os presets eram inexercitáveis).

## C. Verificação em fonte primária (2026-12-09)

Feita por 2 subagentes de leitura web (WebFetch). Tudo o que segue foi lido nas páginas oficiais; o que veio só do resumo automático da parte truncada das páginas está marcado **(resumo)**.

### C.1 Gemini Interactions

- `https://ai.google.dev/api/interactions-api` → **301** → `https://aistudio.google.com/api-reference/interactions-api` (HTTP 200; ~79k de 218k caracteres lidos literalmente, resto **(resumo)**).
- `https://ai.google.dev/gemini-api/docs/interactions` → 301 → `aistudio.google.com/docs/interactions-overview` (200, lido inteiro).
- `https://ai.google.dev/gemini-api/docs/streaming` → 301 → `aistudio.google.com/docs/streaming` (200; ~40k de 76k literal).
- **Não encontrada** nenhuma página de "breaking changes" de maio/2026.

| Ponto | Confirmado | Ação no adapter |
|---|---|---|
| `input` | `string` \| `Content[]` \| `Step[]` | Só usuário → string (1 texto) ou `Content[]`; histórico → `Step[]`. **Antes** enviava `[{role, content}]`, formato que **não aparece** na referência → corrigido |
| Step de usuário | só o nome `UserInputStep` **(resumo)**; o valor de `type` não foi visto | usamos `"user_input"` — **NÃO VERIFICADO** |
| `function_call` step | `id`, `name`, `arguments` (objeto), `type` | inalterado |
| `function_result` step | `call_id`, `name`, `is_error`, `result` (exemplo da referência: array de Content) | **corrigido**: `result: [{type:"text",text}]` + `is_error` (antes `result` string). ⚠️ a página de streaming mostra `result: {content:[…]}` — discrepância entre as próprias páginas |
| `system_instruction` | string | inalterado |
| `generation_config` | `max_output_tokens`, `seed`, `stop_sequences`, `thinking_level`, `tool_choice`… | `tool_choice` movido para cá (`auto`/`any`/`none`); `Tool{name}` (`allowed_tools`) segue recusado. **`temperature`/`top_p` não aparecem no trecho lido** — mantidos, **NÃO VERIFICADOS** |
| Saída estruturada | `response_format` no topo, `{type:"text", mime_type:"application/json", schema}` | **implementado** (antes recusado) |
| `tools` | `{type:"function", name, description, parameters}` | inalterado |
| Resposta | `id`, `model`, `object`, `status` (`in_progress`, `requires_action`, `completed`, `failed`, `cancelled`, `incomplete`, `requires_continuation`), `steps`, `usage` | inalterado (`incomplete`/`requires_continuation` → `FinishReason::Other`) |
| `usage` | `total_input_tokens`, `total_output_tokens`, `total_tokens`, `total_thought_tokens`, `total_cached_tokens`, `total_tool_use_tokens` | inalterado (o adapter já lia os `total_*`) |
| Streaming | `"stream": true` no corpo; eventos `interaction.created`, `interaction.status_update`, `step.start/delta/stop`, `interaction.completed`, `error`; fim `event: done` + `data: [DONE]` | `interaction.start`/`interaction.complete` **não existem** na doc (mantidos só como tolerância) |
| Delta de argumentos | `{"type":"arguments_delta","arguments":"<JSON parcial>"}` | **corrigido** (antes lia a chave `arguments_delta`; mantida como reserva) |
| Delta de raciocínio | `thought_summary` com `content`; `thought_signature` com `signature` | **corrigido** (lê `content`; assinatura descartada) |
| Evento `error` | `data: {"error":{"message","code"},"event_type":"error"}` | teste novo |
| Headers | `x-goog-api-key`, `Content-Type` | inalterado; **`Api-Revision` não encontrado** |

### C.2 Anthropic Messages

Os 5 URLs `docs.anthropic.com/en/...` (api/messages, build-with-claude/structured-outputs, build-with-claude/streaming, api/versioning, api/errors) → **301** → `platform.claude.com/docs/en/...`, todos HTTP 200; 4 das 5 páginas truncadas (~40k caracteres literais, resto **(resumo)**).

Confirmado literalmente: `anthropic-version` obrigatório (página de versionamento; a referência da Messages API o lista como `optional` — contradição na própria doc) com exemplo `2026-10-21`; `x-api-key` e `content-type` nos exemplos; blocos `text` (`minLength: 1`), `image` (`base64` com `media_type` jpeg/png/gif/webp, `url`, `file`), `tool_use`, `tool_result` (`tool_use_id`, `content`, `is_error`; novo `status` incompatível com `is_error`); `output_config.format` com `type: "json_schema"`, `output_format` obsoleto, sem header beta; todos os eventos SSE e payloads; `message_delta.usage` cumulativo; envelope de erro `{"type":"error","error":{type,message},"request_id"}`; 429 `rate_limit_error`, 529 `overloaded_error`, header `request-id`, `retry-after`.
Só **(resumo)**: obrigatoriedade de `max_tokens` (a lista literal não o marca como opcional e todo exemplo envia); `system` como string ou array; lista completa de `stop_reason`; `tool_choice` `none`; a regra "`additionalProperties` deve ser `false`" e as features de JSON Schema não suportadas (recursão, `oneOf`, `not`, `minimum/maximum`, `minLength/maxLength`, `minItems` > 1, `$ref` externo) — o adapter **só** checa `additionalProperties`; as outras restrições ficam para o servidor recusar (400).

### C.3 OpenRouter / NIM / xAI

**NÃO verificados hoje em fonte primária.** As fixtures de `presets_wire.rs` usam traços que eu conheço desses provedores (`provider` e `usage.cost` no OpenRouter, keep-alive `: OPENROUTER PROCESSING`, erro no meio do stream com `finish_reason: "error"`; `reasoning_content` e 400 para `stream_options` no NIM/vLLM; itens `reasoning` e `sequence_number` no xAI Responses), mas são escritas à mão, não gravadas.

## D. Cobertura nova (o que os testes de fato provam)

- **SSRF** (`http.rs`): loopback (`127.0.0.1`, `127.9.9.9`, `localhost`, `LOCALHOST.`, `api.localhost`, `[::1]`, `[::ffff:127.0.0.1]`, `2130706433`) só com opt-in; literais privados/link-local/metadata/CGNAT/ULA/`0.0.0.0` bloqueados **mesmo** com opt-in de loopback e HTTP liberado; `allow_private_hosts` libera só o host listado. DNS injetado: `llm.example` → `10.0.0.7`/`169.254.169.254`/`127.0.0.1`/`::1`/`fd00::5` dá `Blocked` (não retryável) e o resolvedor foi consultado exatamente 1 vez; `localhost` "envenenado" → `10.0.0.7` bloqueado, → `127.0.0.1` conecta; **conexão real** em `127.0.0.1` com opt-in funciona. Pela API pública (`limits_wire.rs`): os 3 adapters recusam loopback sem opt-in; nenhuma requisição chega ao servidor.
- **Anthropic** (`anthropic_wire.rs`): headers exatos (`x-api-key`, sem `authorization`, `anthropic-version`, `content-type`) e corpo exato; versão fixada pelo chamador; tool round trip e `tool_choice`; stream completo do guia (thinking + assinatura não vazada, texto cortado no meio de um `ã`, `input_json_delta` fragmentado, `ping`, usage cumulativo, `ToolCalls`); `error` no stream; stream truncado; bloco desconhecido com chave sensível sanitizado; `output_config` sem `anthropic-beta` e schema aberto recusado com 0 requisições; capabilities `Unknown` bloqueiam tools sem I/O; 429/529/401/400 classificados; chave fora de `Debug`/erros.
- **Gemini** (+3): stream no formato documentado (`event:` = tipo, `arguments_delta`/`arguments`, `thought_summary.content`, `thought_signature`, `event: done`), evento `error` com `code`, tool loop multi-turno enviado como `Step[]` com `system_instruction`/`generation_config`.
- **Presets** (7): `base_url`/id/`Bearer` de cada preset; OpenRouter com `HTTP-Referer`/`X-Title`, `provider`/`models` em `extra`, modelo efetivo ≠ pedido, `provider` preservado em `extra`, keep-alive em comentário e erro no meio do stream (`code "502"`); NIM com `reasoning_content`, tool call e **sem** `stream_options` (`with_stream_usage(false)`), 400 tipado; xAI Responses com item `reasoning`, JSON Schema estrito, usage com cache/raciocínio, stream com `sequence_number`.
- **Limites** (`limits_wire.rs`): timeout antes do 1º byte (200 ms vs servidor de 3 s, termina em < 2 s, `Timeout` retryável); timeout ocioso no meio do stream depois de texto parcial; corpo acima do limite com `content-length` (recusa antes de ler) e **sem** `content-length` (corta durante a leitura), com controle positivo (mesmo corpo passa com limite folgado).
- **Mutação** (feita à mão e revertida; `grep MUTANTE` vazio no fim): (1) `Reach::Public` aceitando qualquer IP → 2 testes falham ✅. (2) Chave fora da lista de segredos do transporte → **todos os testes passaram** ❌, porque toda chave de teste tinha prefixo reconhecido pelo redator por padrão (`sk-`, `AIza`, `nvapi-`). Adicionei `x_api_key_without_known_prefix_is_redacted_from_errors` (chave de gateway sem prefixo, ecoada num 401), que falhou com o mutante (`chave vazou: … x-api-key=gwKey0123456789plainvalue …`) e passa com o código restaurado.

## E. Comandos do estágio 2 e saída real

`export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-llm` (sempre `-p kit-llm`, nunca `--workspace`).

```
$ cargo fmt -p kit-llm -- --check            → (sem saída) fmt exit=0
$ cargo clippy -p kit-llm --all-targets -- -D warnings
    Checking kit-llm v0.1.0 (…/crates/kit/llm)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.19s
$ cargo test -p kit-llm
     Running unittests src/lib.rs        test result: ok. 44 passed; 0 failed
     Running tests/anthropic_wire.rs     test result: ok. 10 passed; 0 failed
     Running tests/gemini_wire.rs        test result: ok. 10 passed; 0 failed
     Running tests/limits_wire.rs        test result: ok. 5 passed; 0 failed
     Running tests/openai_wire.rs        test result: ok. 11 passed; 0 failed
     Running tests/presets_wire.rs       test result: ok. 7 passed; 0 failed
   Doc-tests kit_llm                     test result: ok. 0 passed
$ bash scripts/check-kit-independence.sh
OK: nenhum kit-* depende de chieko-*.   exit=0
```

Ao longo do trabalho o clippy pegou 2 coisas (corrigidas): `manual_async_fn` no `SystemLookup` e `err_expect` num teste. Os testes de loopback **passaram neste ambiente** (com `.no_proxy()`); não reproduzi o HTTP 400 do proxy de sandbox citado no `MEMORY.md`, então não posso afirmar que o sintoma original sumiu lá — só que o cliente agora ignora proxies.

## F. O que NÃO foi verificado (atualizado após probes ao vivo de 2026-12-10)

1. **Provedores sem chave no `.env`:** Anthropic, OpenAI direto e xAI continuam **apenas com fixtures locais** (dono não possui chaves Anthropic/OpenAI no momento). Gemini (`GEMINI_API_KEY`), OpenRouter (`OPENROUTER_API_KEY`) e NVIDIA NIM (`NVIDIA_API_KEY`) foram **verificados ao vivo** (§ G).
2. **Gemini Interactions (o que o probe ao vivo fechou vs o que falta):**
   - `temperature: 0.0` em `generation_config`: ✅ aceito em `gemini-3.5-flash-lite` (`text="PONG"`, `finish=Stop`).
   - SSE `interaction.status_update` + deltas de texto + término com `Completed(Stop)`: ✅ validado ao vivo.
   - Multi-turno stateless via `Step[]` (`user_input` + `function_call` + `function_result`): ☑️ o formato do step foi aceito até a posição 2 (`default_api:get_status`), porém **Gemini 3.x retornou HTTP 400** exigindo `thought_signature` nas partes `functionCall` (`https://aistudio.google.com/docs/thought-signatures`). Ainda **não** foram testados em chave real: round-trip com `thought_signature` capturada, `previous_interaction_id`, `allowed_tools` nem schema completo de `CreateModelInteraction`.
   - Observação de catálogo: `models/gemini-2.5-flash` e `models/gemini-2.5-flash-lite` retornam **HTTP 404** ("no longer available to new users", recomendando `models/gemini-3.5-flash-lite` e a Interactions API).
3. Anthropic: obrigatoriedade de `max_tokens`, `stop_reason` completos e restrições de JSON Schema vieram de resumo; versão `2026-10-21` sem chamada real.
4. xAI: não verificado ao vivo (OpenRouter e NIM hospedado ✅ testados ao vivo em `/v1/models` e Chat Completions).
5. TLS (`rustls`) **exercitado agora** contra Gemini, OpenRouter e NVIDIA NIM via HTTPS real; falta apenas teste contra servidor TLS loopback próprio/pinning misto. `FakeDns` segue nos unitários; `SystemLookup` real funcionou indiretamente nas chamadas ao vivo fora do sandbox.
6. Variantes IPv6 de DNS rebinding além de `::1`/`fd00::5`; resolvedores que devolvem mistura público+privado sem teste específico.
7. Proxy corporativo/mTLS: não suportados (decisão), não testados.

## 1. Arquivos criados (estágio 1)

`crates/kit/llm/`

| Arquivo | Conteúdo |
|---|---|
| `Cargo.toml` | pacote `kit-llm` (herda `version/edition/license/repository/lints` do workspace) |
| `src/lib.rs` | re-exports + doc do crate |
| `src/ids.rs` | `ProviderId`, `ModelId` (newtypes `serde(transparent)`) |
| `src/types.rs` | `Role`, `Message`, `ContentPart` (Text/Image/Audio/ToolCall/ToolResult), `MediaSource`, `ToolDefinition`, `ToolChoice`, `OutputFormat`, `LlmRequest`, `LlmResponse`, `LlmEvent`, `FinishReason`, `Usage`, `ResponseBuilder` (monta resposta a partir de eventos) |
| `src/capabilities.rs` | `Support {Supported, Unsupported, Unknown}`, `Capabilities` (20 flags), `CapabilityTable` por `(provider, model)` com fallback `"*"`, `Capabilities::check` |
| `src/error.rs` | `ProviderError` (Config, Unsupported, Auth, RateLimited{retry_after}, BadRequest, Server, Transport, Timeout, Protocol, Provider; + `Blocked` no estágio 2) + `is_retryable()`/`retry_after()` |
| `src/provider.rs` | trait `LlmProvider` (`id`, `capabilities`, `complete`, `stream`), `LlmEventStream` (`next`, `collect`; abort da task no `Drop`) |
| `src/sse.rs` | `SseParser` incremental (LF/CRLF/CR, BOM, comentários, multi-`data:`, UTF-8 cortado entre chunks, limite por evento) |
| `src/secret.rs` | `Secret` (Debug redigido), `redact_text`, `sanitize_value/map` |
| `src/http.rs` | `HttpConfig`, `AuthScheme`, `EndpointPolicy`, `validate_base_url`, `Transport` (sem redirects, limites, erro tipado), driver SSE |
| `src/openai.rs` | `OpenAiWireAdapter` (Chat Completions + Responses; presets `openai`/`openrouter`/`nvidia_nim`/`xai`; `new` genérico para custom) |
| `src/gemini.rs` | `GeminiAdapter` (Interactions + Generate Content, `x-goog-api-key`) |
| `src/util.rs` | helpers JSON internos |
| `tests/common/mod.rs` | servidor HTTP/1.1 em loopback (fila de respostas, SSE em pedaços com pausa, grava requisições) |
| `tests/openai_wire.rs`, `tests/gemini_wire.rs` | wire fixtures |

## 2. Dependências (só em `crates/kit/llm/Cargo.toml`, versões explícitas)

`reqwest 0.13` (default-features off, feature `rustls`), `serde 1` (derive), `serde_json 1`, `thiserror 2`, `tokio 1` (rt, sync, time), `url 2`; **estágio 2:** `kit-web-fetch` por `path = "../web-fetch"`. Dev: `tokio 1` (rt-multi-thread, macros, net, io-util, time, sync). Nada novo baixado. Nenhuma dependência `chieko-*`.

## 3. Comandos do estágio 1

`cargo fmt`/`--check` ok; `clippy --all-targets -D warnings` ok; `cargo test -p kit-llm` 48 testes (30 unitários + 7 `gemini_wire` + 11 `openai_wire`); independência ok.

## 4. Cobertura do estágio 1 (servidor local, zero rede externa)

- Serialização: round-trip de `LlmRequest`, formato estável de `ContentPart`/`LlmEvent`/`FinishReason`, tabela de capabilities (incl. `Unknown` por padrão).
- SSE: mesma saída com a entrada inteira ou byte a byte; CR/CRLF partidos entre chunks; UTF-8 cortado; sem nome de evento fixo; `[DONE]`; truncamento → erro.
- Streaming OpenAI Chat, Responses, Gemini Generate Content e Interactions.
- Erros: 429 + `Retry-After`, 401/403, 400, 503, 302 (redirect não seguido), erro em body 200, erro no meio do stream.
- Segredos: chave nunca em `Debug`, em mensagens de erro (inclui corpo que ecoa a chave), nem em `extra`/`Other`; Gemini envia a chave só em header.
- Capabilities `Unknown` recusam tools / JSON / mídia antes de qualquer I/O; nome de modelo Gemini malicioso recusado antes da rede.

## 5. Decisões do estágio 1 (e perdas declaradas)

- `LlmProvider` usa `fn … -> impl Future + Send` na declaração do trait; implementações com `async fn`. Sem `dyn`.
- `stream` devolve `LlmEventStream` concreto (canal tokio + task); soltar aborta a task.
- Retry/fallback/cooldown ficam no router (ADR-014 R4).
- `extra` de resposta e `LlmEvent::Other` sanitizados; `extra` de requisição mesclado sem sobrescrever campos gerados.
- Perdas OpenAI-wire: `Developer`→`system` no Chat; `ToolResult.is_error` sem destino; áudio de entrada recusado; Chat envia `max_tokens`; `stream_options.include_usage` configurável.
- `ToolResult.name` opcional (Gemini exige nome da função).
- Redirects desligados.

## 6. NÃO verificado — estado após o estágio 2

1. Nenhuma chamada a API real (continua).
2. ~~Gemini Interactions não verificado em fonte primária~~ → **lido hoje** (§ C.1); restam os itens da § F.2.
3. Generate Content (`parameters` vs `parametersJsonSchema`, `responseJsonSchema`, `functionResponse`): **não reconferido** nesta rodada.
4. OpenAI Responses/Chat, OpenRouter, NIM, xAI: nomes de eventos/campos do repo + conhecimento prévio; ~~sem fixture própria~~ → fixtures dedicadas existem (§ D), mas não conferidas em fonte primária.
5. ~~`EndpointPolicy` não é a proteção SSRF~~ → **feito** (§ B.1).
6. `Retry-After` só em segundos (HTTP-date vira `None`); `retryDelay` do Gemini não lido.
7. ~~Sem teste de timeout/limite de corpo~~ → **feito** (§ D). Ainda sem teste de concorrência, timeout de *conexão* (`connect_timeout`) nem TLS.
8. ~~Sem mutação nos testes de redaction~~ → feito para 2 mutantes (§ D); não há mutação sistemática (`cargo-mutants` não rodado).
9. `Capabilities::text_agent()` é atalho de teste; não há tabela embutida de capabilities por modelo.
10. MSRV não verificado (`rustc 1.100.1`, let-chains, edition 2024).

## 7. Ocorrências (estágio 1, mantidas para o dono)

- Um `tests/wire_fixtures.rs` alheio foi movido para o scratchpad de outra sessão (ver versão anterior deste relatório no git). Nesta rodada não apareceu nenhum arquivo estranho em `crates/kit/llm/`.

## 8. Pendências / próximos passos (consolidado)

1. **Chamadas reais restantes** (fora do CI, caso o dono passe a ter chaves): Anthropic (`x-api-key`, tool loop, `output_config`), OpenAI direto e xAI.
2. **Gemini 3.x / Interactions (novo achado do probe ao vivo):** guardar e reenviar `thought_signature` em `ContentPart::ToolCall` (ou suportar `previous_interaction_id` como padrão no loop de tools do `GeminiAdapter`) para evitar HTTP 400 em multi-turno `Step[]`; reconferir `allowed_tools` e `function_result.result`.
3. Anthropic: devolver blocos `thinking` com assinatura no histórico (exige estender `ContentPart`, análogo ao `thought_signature` do Gemini), mapear `cache_creation_input_tokens`, pré-validar as demais restrições de JSON Schema (`oneOf`, `minimum`, `$ref` externo…) para recusar antes da rede.
4. Decidir suporte a proxy corporativo (hoje `.no_proxy()` fixo); se entrar, precisa de allowlist de destino, porque a guarda DNS deixa de valer atrás de proxy.
5. Teste de `SystemLookup` isolado (ex.: `localhost` do sistema) e de resolução mista público+privado; TLS loopback com certificado de teste.
6. **Wiring & Discovery (ADR-014 + ADR-016):** `ByokRunner` já consome `kit-llm`/`kit-router` no `chieko-executor` (`ProviderError::Blocked`); próximos passos incluem expor `ModelLister` em `kit-llm` (`GET /v1beta/models`, OpenRouter `/api/v1/models`, NIM `/v1/models` já validados ao vivo) e conectar `chieko-settings` + `chieko models` no CLI.
7. Manter `crates/README.md` e `MEMORY.md` sincronizados conforme cada crate/ADR evolui.
8. `embed` e voz seguem fora.

## G. Probes ao vivo (`tests/live_probe.rs`, 2026-12-10)

Executado fora do sandbox com as chaves presentes no `.env` (`GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `NVIDIA_API_KEY`; nenhuma chave foi impressa):

```text
cargo test -p kit-llm --test live_probe -- --ignored --nocapture --test-threads=1
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.08s
```

| Provedor | Endpoints verificados | Resultado observado |
|---|---|---|
| **Gemini** | `GET /v1beta/models?pageSize=100` (header `x-goog-api-key`), `GenerateContent` (`complete` + `stream`), `Interactions` (`complete` + `temperature=0.0` + `stream` + `Step[]`) | `/v1beta/models` → **200 OK** (`page_count=68`, confirma auth por header para ADR-016). `gemini-2.5-flash`/`lite` retornam 404 para novos usuários recomendando `gemini-3.5-flash-lite`. Em `gemini-3.5-flash-lite`: `GenerateContent` (`complete` `"OK"`, `stream`) ✅; `Interactions` `complete` (`"PONG"`, `temperature=0.0`, `extra_keys=["created","service_tier","updated"]`) ✅; `Interactions` `stream` (`Started`, `Other("interaction.status_update")`, `TextDelta("hello")`, `Usage`, `Completed(Stop)`) ✅; `Step[]` multi-turno rejeitado com **HTTP 400** por ausência de `thought_signature` em `functionCall`. |
| **NVIDIA NIM** | `GET https://integrate.api.nvidia.com/v1/models` + `ChatCompletions` (`complete` + `stream` com `stream_options.include_usage=true`) | `/v1/models` → **200 OK** (`33` modelos; campos `created`, `id`, `object`, `owned_by` — confirma catálogo hospedado para ADR-016). `complete` e `stream` em `nvidia/riva-translate-4b-instruct-v2` emitiram texto + `Usage` + `Completed(Stop)` ✅. |
| **OpenRouter** | `GET https://openrouter.ai/api/v1/models` + `ChatCompletions` (`complete` + `stream` em `meta/muse-ember-1.1:free`) | `/api/v1/models` → **200 OK** (`438` modelos; `pricing` em strings `{"prompt":"0","completion":"0"}` e `top_provider`). `complete` e `stream` funcionaram com `extra_keys=["provider","service_tier","system_fingerprint"]` e `reasoning_tokens` ✅. |
