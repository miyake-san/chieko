# Relatório: `kit-llm` descoberta de modelos (ADR-016, Implementation Plan passo 1)

Data: 2026-12-10. Editei apenas `crates/kit/llm/**` e este arquivo. Não houve commit, push, stash
nem reset, e nenhuma dependência nova.

## 0. Resumo

| Item pedido | Estado |
|---|---|
| 1. `src/models.rs`: `ModelInfo`, `Lifecycle`, `ModelLister`, 4 parsers puros, `MAX_PAGES`/`MAX_MODELS`, cursor repetido = erro, sem segredos em `price_hint`/`extra` | ✅ feito (9 testes unitários) |
| 2. `http.rs`: `GET` autenticado no `Transport`, com a mesma guarda SSRF, limite de corpo, timeout e redação | ✅ feito (3 testes unitários, 2 deles com `SystemLookup` real) |
| 3. `ModelLister` em `OpenAiWireAdapter` (com offset no OpenRouter e 404 → `Unsupported("listing")`), `AnthropicAdapter` (`after_id`) e `GeminiAdapter` (`pageToken` + `x-goog-api-key`) | ✅ feito |
| 4. Fixtures em `tests/fixtures/models/` e `tests/models_wire.rs` | ✅ 7 fixtures, 24 testes |
| Teste de `SystemLookup` real com `"localhost"` (sem `FakeDns`) | ✅ 2 testes, ambos passaram neste ambiente |

Gate: `fmt --check` ok, `clippy --all-targets -D warnings` ok, `cargo test -p kit-llm` com
**123 testes passando** (56 unitários + 67 de integração; antes eram 87) e 3 ignorados (os
`live_probe`), `check-kit-independence.sh` ok. As saídas estão na § 4.

## 1. Arquivos

| Arquivo | Mudança |
|---|---|
| `src/models.rs` | **novo** (617 linhas com testes) |
| `src/http.rs` | `Transport::get`, `Transport::get_json` e `send` (privado, usado também pelo `post`), mais 3 testes |
| `src/openai.rs` | `OpenAiListing` (`Plain` / `OpenRouter { page_size }`), `OpenAiPreset::listing`, `OpenAiWireAdapter::with_listing`, campo privado `listing`, `impl ModelLister`. `from_preset` e `openrouter` passam a definir o formato de listagem do preset |
| `src/anthropic.rs` | `impl ModelLister` |
| `src/gemini.rs` | `impl ModelLister` |
| `src/lib.rs` | `pub mod models` e re-exports |
| `tests/models_wire.rs` | **novo**, 24 testes |
| `tests/fixtures/models/*.json` | **novos**: `openai`, `nvidia_nim`, `openrouter`, `anthropic_page1`, `anthropic_page2`, `gemini_page1`, `gemini_page2` |

As mudanças são só aditivas. Não alterei assinatura nem campo público de `LlmRequest`,
`LlmResponse`, `ContentPart`, `Capabilities`, `ProviderError` ou dos construtores. A única
mudança de comportamento: `from_preset(OpenRouter, …)` e `openrouter(…)` agora listam modelos no
formato OpenRouter. Isso só afeta `list_models`, que não existia antes.

`Cargo.lock` aparece modificado no `git status`, mas a mudança (`kit-memory-export` em
`chieko-executor`) é de outro agente.

## 2. APIs exportadas e decisões

### 2.1 API pública nova

```rust
pub const MAX_PAGES: usize = 20;
pub const MAX_MODELS: usize = 5_000;
pub enum Lifecycle { Active, Deprecated, Retired, Unknown }   // serde snake_case, default Unknown
pub struct ModelInfo { provider, id, display_name, context_window, max_output_tokens,
                       lifecycle, declared: Capabilities, price_hint: Option<Value>, extra: Map }
impl ModelInfo { pub fn new(provider, id) -> Self }           // também serve para entrada manual (R2)
pub trait ModelLister {
    fn list_models(&self) -> impl Future<Output = Result<Vec<ModelInfo>, ProviderError>> + Send;
}
pub fn parse_openai_models(&Value) -> Result<Vec<ModelInfo>, ProviderError>;
pub fn parse_anthropic_page(&Value) -> Result<(Vec<ModelInfo>, Option<String>), ProviderError>;
pub fn parse_gemini_page(&Value) -> Result<(Vec<ModelInfo>, Option<String>), ProviderError>;
pub fn parse_openrouter_models(&Value) -> Result<Vec<ModelInfo>, ProviderError>;
pub enum OpenAiListing { Plain, OpenRouter { page_size: u32 } }  // OPENROUTER_PAGE_SIZE = 500
impl OpenAiPreset { pub fn listing(self) -> OpenAiListing }
impl OpenAiWireAdapter { pub fn with_listing(self, OpenAiListing) -> Self }
```

`ModelInfo` implementa `Serialize`/`Deserialize`/`PartialEq` (há teste de ida e volta), para o
futuro `chieko-settings` gravar no cache `models.db`.

### 2.2 Desvios do texto da tarefa e da ADR

- **Os parsers devolvem `Result`.** A tarefa pedia `parse_anthropic_page(&Value) -> (Vec, Option)`.
  Envolvi em `Result` para distinguir "listagem vazia" de "corpo malformado" (sem `data`, cursor
  inválido). Sem isso, um 200 com lixo viraria catálogo vazio e o `refresh` apagaria as linhas
  antigas, o que fere a R6.
- **Os parsers não recebem o provider.** Eles preenchem `provider` com o nome canônico do formato
  (`openai`, `anthropic`, `gemini`, `openrouter`), e `list_models` troca pelo `ProviderId` do
  adapter (teste: adapter `"meu-openai"`). Mantive a assinatura `(&Value)` da tarefa.
- **O OpenRouter não é inferido pelo id.** `OpenAiWireAdapter::new` usa `Plain`. O formato
  OpenRouter vem do preset (`from_preset`/`openrouter`) ou de `with_listing`, explicitamente.

### 2.3 Regras de parsing

| Formato | Mapeamento | Filtro e ciclo de vida |
|---|---|---|
| OpenAI / NIM / xAI (`data[]`) | só `id`; o resto vai para `extra` (`owned_by`, `created`…) | `shutdown_date` não nulo → `Deprecated` |
| Anthropic (`data[]`, `has_more`, `last_id`) | `display_name`, `max_input_tokens` → `context_window`, `max_tokens` → `max_output_tokens`; `capabilities.structured_outputs` → `json_schema_strict`, `capabilities.image_input` → `image_input`; o objeto `capabilities` inteiro fica em `extra` | `lifecycle` em texto (`active`/`deprecated`/`retired`), senão `deprecated_at` não nulo → `Deprecated`, senão `Unknown`. Cursor = `last_id` só quando `has_more == true`; `has_more` sem `last_id` válido → `Protocol` |
| Gemini (`models[]`, `nextPageToken`) | remove o prefixo `models/` (nome fora de `models/` ou com caractere inválido é descartado); `displayName`, `inputTokenLimit`, `outputTokenLimit`; nada em `declared` | descarta quando `supportedGenerationMethods` existe e não contém `generateContent`; `models` ausente = página vazia (o JSON proto3 omite listas vazias); token vazio ou ausente = fim |
| OpenRouter (`data[]`) | `name`, `context_length`, `top_provider.max_completion_tokens`; `pricing` → `price_hint` (sanitizado, strings como vieram); `declared` a partir de `architecture.{input,output}_modalities` e `supported_parameters` (`tools`, `structured_outputs`, `response_format`) | descarta modelo cujo `output_modalities` não tem `text`. **Ausência não vira `Unsupported`**, fica `Unknown` |

O formato de `capabilities` da Anthropic não foi lido em detalhe (a ADR só lista os nomes). Por
isso `support_of` aceita `true`/`false`, `{"supported": bool}` e `"supported"`/`"unsupported"`; o
resto fica `Unknown`.

### 2.4 Segurança

- **Paginação** (`Pager`, privado ao crate):
  - Uma página que ainda traz cursor ao atingir `MAX_PAGES` dá erro, sem buscar a seguinte.
  - Mais de `MAX_MODELS` modelos (contados após filtro e deduplicação) dá erro.
  - Cursor repetido dá erro. A mensagem não ecoa o cursor.
  - Uma página não vazia que só repete modelos já vistos dá erro ("não avança"). Isso pega o
    servidor que ignora `offset` no OpenRouter, caso em que o cursor numérico nunca se repete.
- **Cursor**: string não vazia, com até 1024 caracteres e sem caractere de controle. Entra na
  query por `url::form_urlencoded`.
- **Ids**: não vazios, com até 256 caracteres, sem caractere de controle e sem padrão de chave
  (`redact_text(id) == id`).
- **Segredos, em duas camadas**:
  1. No parser, `extra` passa por `unknown_fields` → `sanitize_map`, e `price_hint` por
     `sanitize_value`. O nome de exibição passa por `redact_text`.
  2. No adapter, `Pager::finish` descarta ids que contêm a **chave real do transporte** e passa
     `Transport::redact` em nome, preço e `extra` (inclusive nas chaves dos objetos). Isso cobre
     um servidor hostil que ecoa uma chave sem prefixo conhecido.
- **GET**:
  - Usa o mesmo cliente do POST: resolvedor com guarda SSRF, sem redirects, `.no_proxy()`,
    `request_timeout` até os headers e `read_json` com `max_body_bytes`.
  - Erros não-2xx são tipados e redigidos, e a URL nunca entra nas mensagens (`without_url`).
  - Tira o `content-type` e mantém os headers de autenticação e os padrão (`anthropic-version`).
- **Gemini**: a chave vai só no header `x-goog-api-key`. Um teste verifica que nenhum path contém
  `key=` nem a chave.
- **404 → `Unsupported("listing")`** só no wire OpenAI, como pedido. No Gemini e na Anthropic um
  404 continua `BadRequest`, porque lá a listagem é documentada (há teste).

### 2.5 Tamanhos de página

| Provider | Parâmetro | Valor usado | Documentado |
|---|---|---|---|
| Anthropic | `limit` | 1000 | máx. 1000 |
| Gemini | `pageSize` | 1000 | máx. 1000 |
| OpenRouter | `limit`/`offset` | 500 | padrão 500 |

Nenhum dos três foi exercitado contra a API real (§ 5).

## 3. O que os testes provam

**Unitários em `models.rs` (9):**
- O pager para quando falta cursor e deduplica.
- Cursor repetido é recusado sem ecoar o cursor.
- `MAX_PAGES` e `MAX_MODELS` são aplicados, inclusive no limite exato.
- Uma página que só repete modelos é recusada.
- `finish` descarta ids que contêm o segredo e redige nome, preço e `extra`.
- Validação de id e de cursor, formatos de `support_of`, codificação da query e serde de
  `Lifecycle`.

**Unitários em `http.rs` (3):**
- `system_lookup_resolves_localhost_to_loopback_only`: chama o `SystemLookup` real
  (`tokio::net::lookup_host`, sem `FakeDns`) com `"localhost"`. Todos os endereços devolvidos são
  loopback, passam no `Reach::Loopback` e não passam no `Reach::Public`.
- `system_lookup_get_to_localhost_with_opt_in_reaches_local_server`: `Transport::new` (ou seja,
  `SystemLookup`) faz um GET a `http://localhost:{porta}` com opt-in e alcança o servidor local.
  Sem opt-in, o mesmo endpoint dá `Blocked`.
- `get_is_blocked_at_dns_like_post`: um nome que resolve para `169.254.169.254` dá `Blocked` no
  GET, com 1 consulta DNS, e a query não aparece no erro.

**`tests/models_wire.rs` (24):**
- **Parsers contra as fixtures**: OpenAI (id sem entrada e id com `\u0000` descartados,
  `shutdown_date`), NIM, OpenRouter (preço em strings, `top_provider`, modelo só-imagem
  descartado, declarações e `Unknown` por ausência), Anthropic com 2 páginas, Gemini com 2 páginas
  (prefixo, `embedContent` descartado, token vazio, `tunedModels/`, `models/../escape`).
- **Erros e serialização**: 8 formatos malformados dão `Protocol`; `ModelInfo` faz ida e volta em
  serde.
- **Fixtures**: nenhuma contém `sk-`, `x-api-key`, `?key=`, `AIza`, `nvapi-`, `xai-` ou `Bearer`.
- **Wire**:
  - OpenAI: `GET /v1/models` com `Authorization: Bearer`, sem `content-type`, corpo vazio e
    `provider` igual ao id do adapter. NIM pelo preset.
  - Presets: cada um escolhe o formato de listagem certo.
  - OpenRouter:
    - Offset `0/2/4` com `page_size = 2`, parando na página curta.
    - Página "cheia" conta os itens brutos, mesmo os filtrados.
    - Servidor que ignora `offset` dá erro com 2 requisições.
  - Anthropic: `after_id=claude-example-haiku` na 2ª requisição; para em `has_more = false`;
    `x-api-key` e `anthropic-version` presentes, sem `authorization`.
  - Gemini: `pageToken` codificado (`%3D`) e só `x-goog-api-key`.
- **Limites**:
  - Cursor repetido no Gemini e na Anthropic dá erro com 2 requisições.
  - `MAX_PAGES`: 20 páginas terminando sem token passam; com token na 20ª, erro com exatamente
    20 requisições.
  - `MAX_MODELS`: 5000 passam; 5001 dão erro.
  - Corpo acima de `max_body_bytes` dá `Protocol`.
  - Servidor lento dá `Timeout` em menos de 2 s.
- **Erros HTTP**:
  - xAI com 404 dá `Unsupported("listing")`, não retryável.
  - 429 mantém `RateLimited` com `retry_after = 3 s`.
  - 404 no Gemini continua `BadRequest`.
- **Chave**:
  - 401/403 que ecoam a chave, nos 3 adapters: `Auth` sem a chave na mensagem nem no `Debug`.
  - 200 hostil (OpenAI e Gemini) que ecoa a chave no `owned_by`, numa chave de objeto em `extra`,
    no nome de exibição, na descrição e num id: o id com a chave some e nada mais contém a chave.

**Mutação manual** (4 mutantes aplicados juntos com `sed`, revertidos, e `grep MUTANTE` vazio no
fim). Cada um derrubou os testes esperados:

| Mutante | Testes que falharam |
|---|---|
| (1) Checagem de cursor repetido desligada | `pager_rejects_repeated_cursor_without_echoing_it`, `repeated_cursor_is_an_error_for_gemini_and_anthropic` |
| (2) `finish` mantém ids com o segredo | `finish_drops_ids_with_secret_and_redacts_text`, `the_key_never_appears_in_errors_or_results` |
| (3) GET mantém `content-type` | `openai_lists_with_authenticated_get_and_adapter_provider_id`, `anthropic_follows_after_id_while_has_more` |
| (4) 404 deixa de virar `Unsupported` | `openai_compatible_404_is_unsupported_listing` |

## 4. Comandos executados e saída real

`CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-llm-discovery`, sempre com
`-p kit-llm`.

```
$ cargo fmt -p kit-llm -- --check                      → sem saída (ok)
$ cargo clippy -p kit-llm --all-targets -- -D warnings
    Checking kit-llm v0.1.0 (…/crates/kit/llm)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.99s
$ cargo test -p kit-llm
     Running unittests src/lib.rs      test result: ok. 56 passed; 0 failed
     Running tests/anthropic_wire.rs   test result: ok. 10 passed; 0 failed
     Running tests/gemini_wire.rs      test result: ok. 10 passed; 0 failed
     Running tests/limits_wire.rs      test result: ok. 5 passed; 0 failed
     Running tests/live_probe.rs       test result: ok. 0 passed; 0 failed; 3 ignored
     Running tests/models_wire.rs      test result: ok. 24 passed; 0 failed
     Running tests/openai_wire.rs      test result: ok. 11 passed; 0 failed
     Running tests/presets_wire.rs     test result: ok. 7 passed; 0 failed
     Doc-tests kit_llm                 test result: ok. 0 passed
$ bash scripts/check-kit-independence.sh
OK: nenhum kit-* depende de chieko-*.
$ grep -rnE "sk-|x-api-key|\?key=|AIza|nvapi-" crates/kit/llm/tests/fixtures/models   → sem saída
```

**Loopback no sandbox:** neste ambiente **todos** os testes que abrem socket TCP em `127.0.0.1`
passaram, inclusive os 2 de `SystemLookup` real e os 24 de `models_wire`. Nenhum
`Operation not permitted` apareceu, então não há teste marcado para revalidação por esse motivo.
O resultado depende do `/etc/hosts` desta máquina (`localhost` → só loopback). Uma máquina que
mapeie `localhost` para outro endereço faria `system_lookup_resolves_localhost_to_loopback_only`
falhar, e nesse caso o teste estaria certo em falhar, porque a guarda recusaria.

Uma ocorrência: dois comandos que eu tinha encadeado com `;` foram recusados pelo classificador de
permissões (a regra da organização proíbe encadear). Rodei de novo um por vez, com o resultado
acima.

## 5. O que NÃO foi feito ou verificado

1. **Nenhuma listagem real foi feita por `list_models`.** As fixtures foram escritas à mão a partir
   dos campos que a ADR-016 lista e dos formatos que os probes ao vivo de 2026-12-10 mostraram.
   Não são gravações e não foram conferidas campo a campo:
   - **Anthropic**: o formato exato de `lifecycle` e de `capabilities` (objeto ou booleano?) não
     foi visto. O parser é tolerante, mas o mapeamento pode ficar `Unknown` na API real.
     `limit=1000` também não foi testado.
   - **OpenRouter**: a paginação por `limit`/`offset` não foi exercitada ao vivo (o probe usou a
     lista completa sem parâmetros). A unidade de `pricing` segue **não confirmada** (por isso é
     só `price_hint`).
   - **Gemini**: `pageSize=1000` não foi testado ao vivo (o probe usou 100). Já está confirmado
     ao vivo que a autenticação por `x-goog-api-key` funciona no `models.list`.
   - **OpenAI direto e xAI**: sem chave. Não se sabe se o xAI tem `GET /v1/models` (a ADR marca
     como não confirmado); se der 404, o adapter devolve `Unsupported("listing")`.
   - **NIM hospedado**: o formato `data[]` foi confirmado ao vivo (33 modelos), mas não por
     `list_models`.
2. **Não alterei `live_probe.rs`** para usar `list_models`. O próximo passo natural é um probe
   `#[ignore]` que chame `list_models()` nos 3 provedores com chave (Gemini, OpenRouter, NIM) e
   grave fixtures redigidas reais (ADR-016 passo 6).
3. **`ByokProvider` não delega `ModelLister`.** Ele fica em `crates/executor`, fora do meu escopo.
4. **O OpenAI não filtra modelos que não são de chat** (embeddings etc.), como a ADR prevê: a
   listagem não traz informação para isso. O `price_hint` não é validado nem convertido.
5. **Não testados**:
   - `MAX_MODELS` com o OpenRouter real (hoje 438 modelos, longe do limite).
   - Resolvedor que devolve uma mistura de IPs públicos e privados.
   - TLS em loopback.
6. **Sem `cargo-mutants`**: a mutação foi manual, com 4 mutantes.

## 6. Pendências

1. **Executor**: `impl ModelLister for ByokProvider` delegando aos 3 adapters.
2. **`chieko-settings` (ADR-016 passo 2)**: gravar `Vec<ModelInfo>` em `catalog_models`
   (`declared` vira JSON de `Capabilities`, `price_hint`/`extra` viram JSON). Um
   `Err(Unsupported("listing"))` deve levar a CLI a oferecer `models add` (entrada manual).
3. **Verificação ao vivo (ADR-016 passo 6)**:
   - Um `refresh` por provider com chave.
   - Confirmar o formato de `capabilities` e `lifecycle` da Anthropic, a paginação do OpenRouter
     e a unidade do seu preço.
   - Substituir as fixtures escritas à mão por respostas reais redigidas.
4. **Atualizar `crates/README.md` e `MEMORY.md`**: estão fora do meu escopo. Para `kit-llm`, citar
   `ModelLister`/`ModelInfo` e a contagem de 123 testes.
