# Relatório — `crates/settings` (`chieko-settings`), ADR-016 passo 2

Data: 2026-12-10. Escopo: só `crates/settings/**` e este relatório. Nada de `git commit/push/stash/reset`.

## 1. Arquivos criados

Criados na ordem pedida (`src/lib.rs` mínimo → `Cargo.toml` válido → módulos), para não quebrar o glob do workspace.

| Arquivo | Conteúdo |
|---|---|
| `crates/settings/Cargo.toml` | `package.name = "chieko-settings"`, `[lints] workspace = true`; deps conforme a lista autorizada (`kit-llm`, `kit-router` por `path`; `chrono`, `rusqlite`, `serde`, `serde_json`, `thiserror`); dev-deps `tempfile`, `tokio` (`macros`, `rt`). Sem `chieko-executor`, sem `sha2`. |
| `crates/settings/src/lib.rs` | Módulos e reexports. |
| `crates/settings/src/schema.rs` | Tipos, `SettingsError`, validação semântica, redação de mensagens do `serde`, `settings_json_schema()`. |
| `crates/settings/src/load.rs` | Leitura em camadas, merge, origens, regra fail-closed do workspace. |
| `crates/settings/src/write.rs` | Escrita restrita a `llm.models`, atômica, com proteção otimista. |
| `crates/settings/src/catalog.rs` | Cache SQLite `models.db`. |
| `crates/settings/src/resolve.rs` | `EnvSource`, candidatos, `CapabilityTable`, `ResolvedAdapter`. |
| `docs/rust-migration/parallel/chieko-settings-report.md` | Este relatório. |

Efeito colateral inevitável: `Cargo.lock` ganhou a entrada `chieko-settings` (só dependências já presentes; nenhum pacote novo; `--offline` em todos os comandos). O mesmo `Cargo.lock` também tem diffs de outros agentes (`chieko-knowledge-graph` em cli/web), que não são meus.

## 2. API pública

Formato do arquivo: chaves pontuadas no topo (`llm.providers`, `llm.models`, `llm.privacy`, `llm.budget_micros`, `llm.max_output_tokens`, `llm.catalog.ttl_hours`, mais `$schema`). Chave desconhecida no topo ou dentro de `llm.*` é erro (typo não passa em silêncio).

**`schema`**
- Tipos: `Settings { schema, llm: LlmSettings }`, `LlmSettings { providers, models, privacy, budget_micros, max_output_tokens, catalog_ttl_hours }` (+ `catalog_ttl_hours()` com padrão 24), `ProviderSettings { kind, preset, api, base_url, api_key: Option<KeyRef>, allow_loopback, allow_private_hosts, locality }`, `ModelSettings { id, provider, model, tasks, locality, context_window, input/output_cost_per_1k_micros, latency_p95_ms, capabilities, enabled }`, `KeyRef { env }`, enums `ProviderKind`, `PresetName`, `ApiKind`, `SettingOrigin { Default | User | Workspace }`.
- `Settings::from_map`, `Settings::validate`, `Settings::to_value`, `ModelSettings::new/validate`.
- `SettingsError`: `WorkspaceForbidden { key }`, `MissingEnvVar { var }`, `ConcurrentModification`, `InvalidModel { id, reason }`, `MissingModelField { id, field, hint }`, `InvalidProvider`, `InvalidSettings`, `TooLarge`, `NoHomeDir`, `Io`, `Json`, `Db`, `CatalogVersion`, `InvalidCatalogInput`, `Provider(ProviderError)`.
- `settings_json_schema() -> serde_json::Value` (draft 2020-12, escrito à mão), `capability_names()`, `SCHEMA_ID`, constantes `KEY_*`.

**`load`**: `load(env, cwd)`, `load_layered(user_path, workspace_path)`, `user_settings_path(env)` (`CHIEKO_SETTINGS_PATH` ou `~/.chieko/settings.json`), `workspace_settings_path(cwd)`, `EffectiveSettings { settings, user_path, workspace_path }` com `origin_of(path)`, `origins()`, `field_origins()`.

**`write`**: `UserSettingsSnapshot::read(path)` (+ `models()`, `path()`, `exists()`), `write_models(&snapshot, &[ModelSettings]) -> Result<UserSettingsSnapshot>`.

**`catalog`**: `Catalog::open/open_in_memory`, `refresh_provider(provider_id, &[ModelInfo], fetched_at) -> usize`, `record_failure(provider_id, error, fetched_at)`, `query(&CatalogFilter { provider, contains, include_retired })`, `context_window(provider, model)`, `fetch_status(provider)`, `is_stale(provider, ttl_hours, now)`, `default_cache_path(env)` (`CHIEKO_CACHE_DIR` ou `~/.chieko/cache/models.db`), `CatalogModel`, `FetchStatus`.

**`resolve`**: trait `EnvSource` (+ `ProcessEnv`, `MapEnv`, e blanket impl para `Fn(&str) -> Option<String>`), `read_key`, `resolve_candidates(&Settings, Option<&Catalog>) -> Vec<ModelCandidate>`, `capability_table(&Settings)`, `build_adapter(&Settings, provider_id, &env)`, `build_adapters(&Settings, &env)` (só providers com modelo habilitado), `ResolvedAdapter::{OpenAi(OpenAiWireAdapter), Gemini(GeminiAdapter), Anthropic(AnthropicAdapter)}` (variantes públicas, `From<...>` para cada uma; implementa `LlmProvider` e `ModelLister`). Conversão para `ByokProvider` é um `match` de 3 braços na CLI (as variantes são as mesmas).

## 3. Comandos executados e resultado

Todos com `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-settings`, `-p chieko-settings`, `--offline`, um comando por chamada.

| Comando | Resultado |
|---|---|
| `cargo check --offline -p chieko-settings` (só `lib.rs` + `Cargo.toml`) | OK (avisos esperados de dependências ainda não usadas) |
| `cargo test --offline -p chieko-settings` | **60 passed, 0 failed**; doctests 0 |
| `cargo fmt -p chieko-settings` e depois `cargo fmt -p chieko-settings -- --check` | `--check` sem saída (verde) |
| `cargo clippy --offline -p chieko-settings --all-targets -- -D warnings` | verde, 0 warnings |
| `scripts/check-kit-independence.sh` | `OK: nenhum kit-* depende de chieko-*.` |

Testes por área (60): schema 10, load 12, write 9, catalog 12, resolve 17.

## 4. Cobertura dos critérios de verificação do ADR-016

- **Precedência de merge** (`load::workspace_overrides_user_per_key_with_origins`, `merge_is_deterministic_…`, `load_uses_env_and_cwd`, `workspace_equal_to_user_file_is_skipped`) e origem de cada campo (`origin_of`, `field_origins`).
- **Substituição de array** (`load::workspace_replaces_arrays_instead_of_concatenating`).
- **Rejeição fail-closed de `llm.providers` no workspace** (`workspace_with_providers_is_rejected_fail_closed`; `workspace_endpoint_redefinitions_are_all_rejected` cobre `llm.providers.*.base_url`, `{"llm":{"providers":…}}`, `base_url`/`api_key` dentro de entradas de modelo, `allow_loopback`, `allow_private_hosts` em qualquer profundidade). O erro cita o caminho da chave.
- **Escrita atômica sob modificação concorrente** (`write::refuses_when_file_changed_since_read`, `second_writer_from_same_snapshot_loses`, `modification_between_temp_write_and_rename_is_detected`, `file_created_after_snapshot_of_missing_file_is_detected`): arquivo externo preservado byte a byte, sem temporário sobrando.
- **Mapeamento determinístico de `ModelCandidate`** (`candidates_map_deterministically_with_priority_equal_to_index`, `reordering_…`, `entry_locality_beats_provider_locality`) e **erros de campos ausentes** (`missing_locality_is_an_explicit_error`, `missing_context_window_is_an_explicit_error_unless_catalog_has_it`); também `candidates_feed_the_router_policy` roda os candidatos em `RoutePolicy::v1().decide`.
- **Falha de refresh mantendo catálogo antigo** (`catalog::failed_refresh_keeps_old_rows_and_records_the_error`, `refresh_failure_midway_rolls_back_…` com trigger SQLite que aborta o INSERT no meio da transação, `failure_before_any_success_…`), `user_version` fail-closed (`newer_user_version_is_refused_without_touching_the_db`), WAL/`busy_timeout=5000`/tabelas (`open_sets_wal_busy_timeout_and_user_version`).
- **Ausência de segredos em erros/`Debug`**: `schema::literal_secret_in_wrong_field_never_appears_in_error` (chave colada em `api_key`, `kind`, `privacy`, capability, número), `key_ref_accepts_only_names_and_never_echoes`, `load::invalid_json_…_without_echo`, `resolve::debug_and_errors_never_expose_the_key`, `missing_env_var_error_names_the_variable_only`, `ssrf_guard_error_does_not_leak_url_or_key`, `trait_delegation_does_not_leak_the_key_on_transport_failure`, `catalog::secrets_are_redacted_before_hitting_the_disk` (inspeciona `models.db` e `-wal`).

## 5. Decisões tomadas

1. **Chaves pontuadas no topo** (como o exemplo do ADR). `deny_unknown_fields` em todos os níveis, inclusive o topo: o schema (`additionalProperties: false`) e o carregador concordam.
2. **Fail-closed amplo no workspace**: além de `llm.providers`, recusa em qualquer profundidade os nomes `providers`, `base_url`, `api_key`, `allow_loopback`, `allow_private_hosts`, `preset`. Roda antes do merge e antes de qualquer outro erro de validação.
3. **Proteção otimista por conteúdo, não por SHA-256**: `sha2` não estava na lista de dependências autorizadas. O snapshot guarda os bytes lidos (limite 1 MiB) e a comparação por igualdade de bytes é equivalente ao hash para este fim. Checa duas vezes (antes de montar a escrita e logo antes do `rename`). `Debug` do snapshot não imprime o conteúdo.
4. **`write_models` exige que o provider da entrada exista em `llm.providers` do próprio arquivo de usuário** (R5: providers só vivem no escopo de usuário). Consequência: `models add` precisa de um provider já definido.
5. **`ModelCandidate.capabilities`** = nomes dos campos `Supported` em `ModelSettings.capabilities`; `Unsupported`/`Unknown` não entram.
6. **Custos**: só os valores escritos nas configurações; sem preço escrito = 0 (o catálogo nunca alimenta custo, conforme o ADR). O catálogo só preenche `context_window`.
7. **Adapters usam a chave do provider em `llm.providers` como `ProviderId`** (não o id do preset), para casar com `ModelCandidate.provider` e com a `CapabilityTable`. Usa `OpenAiWireAdapter::new` + `with_listing(preset.listing())` em vez de `from_preset`.
8. **Defaults de API** (não definidos no ADR): `chat_completions` (openai) e `generate_content` (gemini). O usuário troca por `"api"`.
9. **Segredos em mensagens de erro**: mensagens do `serde`/`serde_json` passam por `scrub_serde_message` (remove strings entre aspas duplas e o valor de `unknown variant`, aplica `redact_text`). O nome em `KeyRef.env` precisa ser um identificador `[A-Za-z_][A-Za-z0-9_]*` e não pode "parecer chave" (`redact_text` inalterado), para que uma chave colada em `env` não seja ecoada por `MissingEnvVar`. `base_url` com credenciais, `?query` ou `#fragmento` é recusada na carga (o `Debug` de `ProviderSettings` não pode vazar).
10. **Variável vazia ou só espaços = ausente**; o valor é aparado antes de virar `kit_llm::Secret`.
11. **Workspace igual ao arquivo de usuário** (por exemplo `cwd = $HOME`): a camada de workspace é ignorada (comparação por `canonicalize`), senão o próprio arquivo do usuário seria recusado.
12. **`build_adapters` só constrói providers com modelo habilitado** (um provider sem uso não exige chave).
13. **`catalog_fetch.fetched_at` na falha = instante da tentativa**; o instante do último sucesso é `MAX(catalog_models.fetched_at)` (`FetchStatus.last_success_at`). `model_count` na falha continua refletindo as linhas preservadas. O DDL é exatamente o do ADR.
14. **`ModelInfo` é re-sanitizado ao gravar** (`sanitize_value` em `extra`/`price_hint`, `redact_text` em nome e erro), mesmo que o `kit-llm` já o faça.

## 6. Divergências e pontos do ADR a revisar

- O exemplo JSON do ADR-016 **não passaria no carregador**: `main`/`quick` não têm `locality` na entrada nem no provider `anthropic`, e o ADR diz que não há padrão. Segui o texto normativo (erro explícito). O exemplo precisa de `"locality": "cloud"` (no provider ou na entrada) — sugiro ajustar o ADR/`docs/settings.md`.
- `Settings.validate()` roda no carregamento: uma entrada de `llm.models` cujo provider não existe em `llm.providers` falha já em `load`, não só em `resolve`.

## 7. O que NÃO foi feito ou verificado

- **Nenhuma rede**: nenhum teste de `list_models` contra servidor (nem fixture HTTP local, para não depender de socket loopback no sandbox). O teste `trait_delegation_…` tenta uma conexão a `127.0.0.1:1` e só afirma que o erro não vaza a chave; não prova o caminho feliz de `ResolvedAdapter::list_models`/`complete`. A delegação das três variantes está coberta apenas por compilação e pela construção/`id()`/`capabilities()`.
- **Sem teste de mutação** (não removi a checagem de workspace nem a de concorrência para ver os testes falharem), ao contrário do que outros crates fizeram.
- **Sem CLI** (`chieko models …`, `chieko settings schema`, `--byok`), **sem `ByokProvider`/`LlmRouter` ligados** (passos 3–4 do ADR) e **sem docs** (`docs/settings.md`, `env.example`, `crates/README.md`, `MEMORY.md`): fora do escopo desta tarefa.
- **JSON Schema não foi validado com um validador externo** (não há crate de validação no workspace). Os testes só conferem consistência estrutural: chaves de `properties` iguais aos campos serializados, enums iguais aos nomes `serde`, `key_ref` sem campo de valor. Regras entre campos (preset × `base_url`, `api` por `kind`, provider existente, proibição no workspace) ficam no carregador, não no schema.
- **Janela residual de corrida** entre a última checagem e o `rename` (sem lock de arquivo; um editor externo pode ganhar nessa janela de microssegundos). O `fsync` do diretório é melhor esforço (erro ignorado).
- **Chaves reordenadas** alfabeticamente e comentários não preservados ao regravar (C5 do ADR; JSON estrito).
- **Sem limite de profundidade/tamanho além de 1 MiB por arquivo**; symlinks no caminho de `./.chieko/settings.json` não são tratados de forma especial.
- **Plataformas**: testado só em macOS (Darwin). `USERPROFILE` foi coberto por teste unitário com `MapEnv`, não em Windows. Permissões do arquivo regravado só preservam as do original (não força `0600`).
- **MSRV não verificada** (toolchain local `rustc 1.100.1`).
- Presets `nvidia_nim`/`xai` e OpenRouter via `base_url` próprio (sem `OpenAiListing::OpenRouter`) não têm opção de listagem configurável além do preset.
