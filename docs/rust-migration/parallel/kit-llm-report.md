# Relatório — `kit-llm` (ADR-014, estágio 1: contrato + 2 adapters)

Data: 2026-12-09 · Escopo editado: `crates/kit/llm/**` e este arquivo. Sem commit/push/stash/reset.

## 1. Arquivos criados

`crates/kit/llm/`

| Arquivo | Conteúdo |
|---|---|
| `Cargo.toml` | pacote `kit-llm` (herda `version/edition/license/repository/lints` do workspace) |
| `src/lib.rs` | re-exports + doc do crate |
| `src/ids.rs` | `ProviderId`, `ModelId` (newtypes `serde(transparent)`) |
| `src/types.rs` | `Role`, `Message`, `ContentPart` (Text/Image/Audio/ToolCall/ToolResult), `MediaSource`, `ToolDefinition`, `ToolChoice`, `OutputFormat`, `LlmRequest`, `LlmResponse`, `LlmEvent`, `FinishReason`, `Usage`, `ResponseBuilder` (monta resposta a partir de eventos) |
| `src/capabilities.rs` | `Support {Supported, Unsupported, Unknown}`, `Capabilities` (20 flags), `CapabilityTable` por `(provider, model)` com fallback `"*"`, `Capabilities::check` |
| `src/error.rs` | `ProviderError` (Config, Unsupported, Auth, RateLimited{retry_after}, BadRequest, Server, Transport, Timeout, Protocol, Provider) + `is_retryable()`/`retry_after()` |
| `src/provider.rs` | trait `LlmProvider` (`id`, `capabilities`, `complete`, `stream`), `LlmEventStream` (`next`, `collect`; abort da task no `Drop`) |
| `src/sse.rs` | `SseParser` incremental (LF/CRLF/CR, BOM, comentários, multi-`data:`, UTF-8 cortado entre chunks, limite por evento) |
| `src/secret.rs` | `Secret` (Debug redigido), `redact_text`, `sanitize_value/map` |
| `src/http.rs` | `HttpConfig`, `AuthScheme`, `EndpointPolicy`, `validate_base_url`, `Transport` (sem redirects, limites, erro tipado), driver SSE |
| `src/openai.rs` | `OpenAiWireAdapter` (Chat Completions + Responses; presets `openai`/`openrouter`/`nvidia_nim`/`xai`; `new` genérico para custom) |
| `src/gemini.rs` | `GeminiAdapter` (Interactions + Generate Content, `x-goog-api-key`) |
| `src/util.rs` | helpers JSON internos |
| `tests/common/mod.rs` | servidor HTTP/1.1 em loopback (fila de respostas, SSE em pedaços com pausa, grava requisições) |
| `tests/openai_wire.rs`, `tests/gemini_wire.rs` | wire fixtures |

Nenhum arquivo fora de `crates/kit/llm/**` foi editado por mim, exceto este relatório. Efeito colateral inevitável: o cargo atualizou `Cargo.lock` (nova entrada `kit-llm`; arquivo compartilhado).

## 2. Dependências adicionadas (só em `crates/kit/llm/Cargo.toml`, versões explícitas)

`reqwest 0.13` (default-features off, feature `rustls`), `serde 1` (derive), `serde_json 1`, `thiserror 2`, `tokio 1` (rt, sync, time), `url 2`. Dev: `tokio 1` (rt-multi-thread, macros, net, io-util, time, sync). Todas já estavam no `Cargo.lock`; nada novo foi baixado por mim. Nenhuma dependência `chieko-*`.

## 3. Comandos executados e resultado

`CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-llm` (caminho **absoluto**; relativo cai dentro do cwd).

| Comando | Resultado |
|---|---|
| `cargo fmt -p kit-llm` / `--check` | ok |
| `cargo clippy -p kit-llm --all-targets -- -D warnings` | ok, 0 warnings (corrigi 4 `collapsible_if`; nos testes de integração usei `#![allow(clippy::unwrap_used, expect_used, panic)]`, pois `clippy.toml` só cobre funções `#[test]`) |
| `cargo test -p kit-llm` | **48 testes passam**: 30 unitários + 7 `gemini_wire` + 11 `openai_wire`; 0 doctests |
| `bash scripts/check-kit-independence.sh` | `OK: nenhum kit-* depende de chieko-*.` |

Nunca rodei `--workspace`.

## 4. O que os testes de fato cobrem (servidor local, zero rede externa)

- Serialização: round-trip de `LlmRequest`, formato estável de `ContentPart`/`LlmEvent`/`FinishReason`, tabela de capabilities (incl. `Unknown` por padrão).
- SSE: mesma saída com a entrada inteira ou byte a byte; CR/CRLF partidos entre chunks; UTF-8 cortado; sem nome de evento fixo (decoders usam `data.type`; teste com `event:` trocado de propósito); `[DONE]`; truncamento → erro.
- Streaming OpenAI Chat (texto, usage, tool calls fragmentados), Responses (texto, reasoning, function call por deltas, evento desconhecido preservado em `Other` **sem** a chave `api_key`), Gemini Generate Content (functionCall + usage) e Interactions (`interaction.*`/`step.*`/`[DONE]`, argumentos parciais).
- Erros: 429 + `Retry-After: 7` → `RateLimited` retryável; 401/403, 400, 503, 302 (redirect não seguido), erro dentro de body 200, erro no meio do stream.
- Segredos: chave nunca em `Debug` de adapter/config/transport, nem em mensagens de erro (inclui corpo de erro do servidor que ecoa a chave), nem em `extra`/`Other`; Gemini envia a chave só em header (`x-goog-api-key`), nunca na URL.
- Capabilities: com `Unknown`, tools / JSON mode / JSON Schema / mídia são recusados **antes** de qualquer I/O (servidor registra 0 requisições). Nome de modelo Gemini com `/`, `..`, `?` é recusado antes da rede.

## 5. Decisões de design (e perdas declaradas)

- `LlmProvider` usa `fn … -> impl Future + Send` em vez de `async fn` literal na declaração do trait (o lint `async_fn_in_trait` + `-D warnings` e a ausência de garantia de `Send`); as implementações usam `async fn`. Sem `dyn`.
- `stream` devolve um `LlmEventStream` concreto (canal tokio + task); soltar o valor aborta a task.
- Retry/fallback/cooldown **não** estão no crate (ficam no router, ADR-014 R4).
- `extra` em `LlmResponse` e `LlmEvent::Other` passa por `sanitize_*`; `extra` em `LlmRequest` é mesclado no corpo sem sobrescrever campos gerados (o chamador é responsável por não pôr segredos ali).
- Perdas OpenAI-wire: `Developer`→`system` no Chat; `ToolResult.is_error` sem destino; áudio de entrada recusado; Chat envia `max_tokens`; `stream_options.include_usage` configurável (`with_stream_usage`).
- `Message.tool_call_id` do rascunho da pesquisa foi omitido (redundante com `ToolResult.id`); `ToolResult.name` opcional foi adicionado porque o Gemini exige o nome da função.
- Redirects desligados (evita vazar chave em redirect).
- Fora do pedido: não implementei `embed`, voz, Anthropic.

## 6. NÃO feito / NÃO verificado

1. **Nenhuma chamada a API real** (OpenAI, Gemini, OpenRouter, NIM, xAI). Todo o wire foi validado contra fixtures que **eu escrevi**, a partir da pesquisa do repo e do meu conhecimento; um erro de formato compartilhado entre adapter e fixture passaria nos testes.
2. **Gemini Interactions: não verificado em fonte primária.** Só consegui resumos de busca (2 consultas, `ai.google.dev`) confirmando: `step.start`/`step.delta`/`step.stop`/`interaction.completed`, `arguments_delta`, steps `model_output`/`function_call`, `status: requires_action`. **Não confirmei**: formato exato do campo `input` com histórico multi-turno (`role`/`content`, `function_result`/`call_id`), nomes dos campos de `usage`, `system_instruction`, `generation_config`, evento `interaction.created` vs `interaction.start` (aceito os dois), header `Api-Revision`. Por isso Interactions recusa `OutputFormat` ≠ `Text` e `tool_choice` ≠ `Auto` (use `extra`). A documentação mudou em maio/2026 (guia de breaking changes) — revisar.
3. Generate Content: `parameters` (subconjunto OpenAPI) em vez de `parametersJsonSchema`; `responseJsonSchema` para JSON Schema; formato de `functionResponse`. Baseado em conhecimento prévio, não reconfirmado hoje.
4. OpenAI Responses/Chat, OpenRouter, NIM, xAI: nomes de eventos/campos vêm do repo + conhecimento prévio; **NIM, xAI e OpenRouter não têm fixture própria** (só o adapter genérico testado em loopback). Presets de `base_url` não foram exercitados.
5. **`EndpointPolicy` não é a proteção SSRF da ADR-013**: aceita HTTPS para qualquer host e não resolve DNS/IP privado; HTTP só para loopback/lista. Pendente integrar com o guard de `kit-web-fetch`.
6. `Retry-After` só em segundos (HTTP-date vira `None`). Corpo de erro de 429 do Gemini (`retryDelay`) não é lido.
7. Sem teste de timeout (conexão/idle/total) nem de corpo acima do limite; sem teste de concorrência; sem proxy corporativo/mTLS; TLS (`rustls`) nunca exercitado (só HTTP loopback).
8. Sem mutação nos testes de redaction (não verifiquei que eles falham se a redaction for removida).
9. `Capabilities::text_agent()` marca tudo como `Supported`; é atalho de teste/config — não representa nenhum modelo real. Não há tabela embutida de capabilities por modelo.
10. MSRV não verificado (toolchain local `rustc 1.100.1`; usa let-chains, edition 2024).

## 7. Ocorrência durante o trabalho (para o dono)

- Existia em `crates/kit/llm/tests/wire_fixtures.rs` um arquivo que **eu não escrevi** (timestamp 15:50:51), escrito contra outra API (`SecretString`, `GeminiConfig`, `CapabilityState`, `ConversationId`…) e que não compilava contra o crate; indica que outro agente trabalhou no mesmo diretório. Meus `src/*` estavam íntegros. Para destravar `cargo test -p kit-llm`, **movi** (não apaguei) o arquivo para
  `/private/tmp/claude-502/-Volumes-miyake-san-data-projects-chieko/451e65ba-3112-43ed-b8f1-dc1c858ffdac/scratchpad/foreign/wire_fixtures.rs`. Se havia um segundo agente com `src` próprio, pode ter sobrescrito/ser sobrescrito — vale conferir.
- Durante a primeira compilação o workspace estava quebrado por `crates/kit/memory-export` (de outro agente, `btreemap` ausente em `[workspace.dependencies]`); resolveu sozinho depois de alguns minutos. Não toquei nisso.

## 8. Pendências / próximos passos

1. Verificar Interactions e Generate Content em fonte primária (abrir `ai.google.dev/api/interactions-api` e a guia de breaking changes de maio/2026) e corrigir adapter + fixtures.
2. Fixtures gravadas (redigidas) de respostas reais de OpenAI/OpenRouter/NIM/xAI.
3. Integrar `EndpointPolicy` ao guard SSRF (ADR-013).
4. `AnthropicAdapter` (`/v1/messages`, `x-api-key`, `anthropic-version`, `output_config.format`).
5. `kit-router` (RoutePolicy, retry com `backon`, cooldown) e `RubricJudge` — fora deste crate.
6. Testes de timeout/idle/limite de corpo; `embed`.
7. Atualizar `crates/README.md` e `MEMORY.md` (não editei, por instrução).
