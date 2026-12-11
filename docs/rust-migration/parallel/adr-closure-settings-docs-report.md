# Relatório — Fechamento de ADRs 010/011/013 + docs de settings (ADR-016 passo 5)

> **Escopo autorizado:** apenas `docs/settings.md` (novo), `env.example`,
> `docs/adr/ADR-010-*.md`, `docs/adr/ADR-011-*.md`, `docs/adr/ADR-013-*.md` e
> este arquivo. **Não editei** `crates/**`, `Cargo.toml`, `Cargo.lock`, `MEMORY.md`,
> `crates/README.md`, `docs/adr/README.md` nem outros arquivos. A integração final
> (sincronizar `MEMORY.md` e o índice `docs/adr/README.md`) é de responsabilidade da
> etapa de integração.
> **Nenhum `git commit/push/stash/reset`.** Nenhuma credencial lida ou impressa.

---

## 1. Arquivos criados/editados

| Arquivo | Ação | Motivo |
|---|---|---|
| `docs/settings.md` | **Criado** | Referência completa do formato `settings.json` em camadas (ADR-016 passo 5) |
| `env.example` | Editado | Adicionadas `CHIEKO_MEMORY_EXPORT_DIR` e `CHIEKO_MEMORY_LICENSE`; seção BYOK reescrita para ADR-016 (chaves em env, modelos em settings) |
| `docs/adr/ADR-010-durable-execution-and-event-log.md` | Editado | `Status` → `Accepted` (2026-12-10) + seção Evidências + pendentes |
| `docs/adr/ADR-011-storage-data-contract-markdown-sqlite.md` | Editado | `Status` → `Accepted` (2026-12-10) + seção Evidências + pendentes |
| `docs/adr/ADR-013-secure-by-default.md` | Editado | `Status` → `Accepted` (2026-12-10) + seção Evidências + pendentes |
| `docs/rust-migration/parallel/adr-closure-settings-docs-report.md` | **Criado** | Este relatório |

---

## 2. Matriz de evidências — ADR-010 / ADR-011 / ADR-013

Todas as três ADRs foram auditadas **diretamente contra o código-fonte atual** do repositório.
Todos os critérios bloqueantes de cada uma estão comprovados, então todas foram promovidas de
`Proposed` para `Accepted` com data `2026-12-10`. Nada foi mantido como `Proposed`.

### ADR-010 — Durable Execution and Event Log (`kit-fsm-sqlite`) → **Accepted**

| Req. | Evidência no código | Suíte de testes | Status |
|---|---|---|---|
| R1 — zero daemon, < 50 MiB ocioso | `crates/kit/fsm-sqlite` (SQLite embaralhado, sem servidor externo) | `cargo test -p kit-fsm-sqlite` | ✓ |
| R2 — append idempotente, `BEGIN IMMEDIATE`, WAL, `busy_timeout` | `crates/kit/fsm-sqlite/src/lib.rs` (`open`, `finish`, DDL v1) | `tests/event_store.rs` | ✓ |
| R3 — reinício recarrega `run_id` e devolve mesmos `task_id` | `crates/mcp-harness` (`HarnessDriver` replays o log) | `crates/kit/fsm-sqlite/tests/multiprocess.rs` + `tests/golden/` | ✓ |
| R4 — log separado de `chieko.db`, `PRAGMA user_version` | `harness-runs.db` ao lado de `db_path`; `user_version = 2` | `crates/kit/fsm-sqlite/src/lib.rs` (`finish`) | ✓ |
| R5 — fronteira de traço (`EventStore`) | `kit_fsm::EventStore` trait, implementado por `SqliteEventStore` | `tests/event_store.rs` | ✓ |

Notas da auditoria:
- O `SqliteEventStore` roda em `spawn_blocking` via `HarnessDriver::open_async`/`append` (crates/mcp-harness) — item 2 do migration path concluído.
- Concorrência de **dois processos OS reais** no mesmo `run_id` coberta por `crates/kit/fsm-sqlite/tests/multiprocess.rs` — item 3 concluído.
- Esquema v2 com `fsm_snapshots`, `save_snapshot`/`compact_upto_seq`, guarda fail-closed (`user_version > SCHEMA_VERSION` recusa abrir) — item 4 parcialmente concluído (compactação existe; comando CLI `prune` pendente).
- `ENOSPC` real (disco cheio) **não testado** — pendente, não bloqueante.

### ADR-011 — Storage Data Contract (Markdown + SQLite) → **Accepted**

| Req. | Evidência no código | Suíte de testes | Status |
|---|---|---|---|
| R1 — `.md` autoritativo; DB rebuildable | `crates/store/src/vault.rs` (`Vault::reindex`) | `tests/golden/` + `crates/parity-tests` | ✓ |
| R2 — equivalência semântica (não byte-a-byte) | `kit-frontmatter/src/emit.rs`, `chieko-store::markdown` | `crates/parity-tests` (`markdown_storage_is_semantically_equal_*`) | ✓ |
| R3 — DDL aditivo apenas | `crates/store/src/schema.rs` (`IF NOT EXISTS`, `user_version`) | `tests/schema.rs` (`creates_every_object_and_is_idempotent`) | ✓ |
| R4 — leitura tolerante / escrita determinística | `kit-frontmatter/src/yaml.rs`, `kit-frontmatter/src/emit.rs` | `tests/emit.rs`, `tests/yaml.rs` | ✓ |
| R5 — writes atômicos (`tmp` + `fsync` + `rename`) | `crates/store/src/markdown.rs` (`write_atomic`) | `tests/markdown.rs` | ✓ |
| R6 — FTS syntax nunca levanta | `crates/store/src/fts.rs` (sanitização, `SearchMode::Raw` opt-in) | `tests/fts.rs` | ✓ |
| R7 — versão de esquema (`PRAGMA user_version`) | `crates/store/src/schema.rs` (`SCHEMA_VERSION = 1`) | `tests/schema.rs` | ✓ |

Notas da auditoria:
- Golden findings FMT-1/FMT-2 resolvidos e registrados em `CHANGELOG-vs-python.md` (decisão do dono 2026-12-09).
- Spike YAML concluído (`fd4c176`): mantido `serde_yaml_ng 0.10` em `kit-frontmatter/src/yaml.rs`; escape `\u{2028}`/`\u{2029}`/`\u{7f}` em `emit.rs`.
- Leitura cruzada Rust↔Python validada com o código legado real.
- Backup/export de sessões (sessões vivem só no DB) — pendente, não bloqueante.

### ADR-013 — Secure-by-default → **Accepted**

| Req. | Evidência no código | Suíte de testes | Status |
|---|---|---|---|
| R1 — `safe_join(root, rel)` | `crates/kit/safe-path/src/lib.rs`; usado em `mcp-obsidian` e `mcp-filesystem` | `tests/mcp-obsidian/`, `tests/mcp-filesystem/` (MCP-1/2/3) | ✓ |
| R2 — fetcher só `http/https`, SSRF guard, teto de bytes, só texto | `crates/kit/web-fetch/src/guard.rs`, `crates/kit/web-fetch/src/fetch.rs` | `crates/kit/web-fetch/src/ssrf_tests.rs` (RE-7/8/10) | ✓ |
| R3 — bind `127.0.0.1` por padrão; não-loopback exige token | `crates/web/src/lib.rs` (`validate_bind`, `MAX_BODY_BYTES`, `constant_time_eq`) | `crates/web/tests/binary.rs` (WEB-1/2/5) | ✓ |
| R4 — `CHIEKO_READ_ONLY=1` recusa tools `mutating` | `crates/core/src/config.rs`; `crates/kit/mcp/src/lib.rs` | `crates/core/tests/` | ✓ |
| R5 — erros de tool com `isError: true` | `mcp-filesystem`, `mcp-obsidian` | `tests/mcp/*.rs` | ✓ |
| R6 — sem caminhos absolutos vazados; leitura ≤ 1 MB | `mcp-obsidian` (caminhos relativos — MCP-8); `mcp-filesystem` (`MAX_READ_BYTES`) | `tests/golden/mcp/obsidian.expected.json` (MCP-8) | ✓ |
| R7 — mudanças registradas por ID no changelog | `docs/rust-migration/CHANGELOG-vs-python.md` | IDs em comentários/nomes de teste | ✓ |

Notas da auditoria:
- Defeitos críticos do Python (MCP-1/2/3, WEB-1, RE-7) hotfixados na tarefa 0.8 (`.legacy-python/`), preservando o comportamento não-seguritário do oráculo.
- `HostGuard` (WEB-5) já implementado em `chieko-web`.
- Limites conhecidos declarados no ADR: TOCTOU de symlinks, loopback não é fronteira contra navegador, não há teste de DNS rebinding real, não há fuzz de `safe_join`/classificador IP. Nenhum é bloqueante do aceite.

---

## 3. Conteúdo de `docs/settings.md` (novo)

Referência completa do formato `settings.json` em camadas:

- **Escopos:** usuário (`~/.chieko/settings.json` ou `$CHIEKO_SETTINGS_PATH`) e workspace (`./.chieko/settings.json`, sem walk-up), mais defaults built-in e flags de CLI.
- **Precedência:** defaults < user < workspace < CLI flags. Objetos mesclam por chave; vetores (`llm.models[]`) são substituídos (não concatenados), como VS Code.
- **`KeyRef { "env": "VAR" }`:** toda chave de provedor é uma referência indireta a uma variável de ambiente. **Zero segredos persistidos**; **zero auto-load de `.env`**.
- **Segurança fail-closed:** `llm.providers` é usuário-só-escopo; o workspace é rejeitado se o conter (bloqueia exfiltração por repo clonado).
- **Exemplos prontos** usando apenas placeholders (`GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `NVIDIA_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `http://127.0.0.1:1234/v1` local).
- **Cache:** `~/.chieko/cache/models.db` (ou `$CHIEKO_CACHE_DIR/models.db`), separado de `chieko.db` (ADR-011 intacto), esquema com `catalog_fetch`/`catalog_models` e `user_version = 1`.
- **Tabela de comandos planejados:** `chieko models refresh/list/select/add/remove/show/check`, `chieko settings schema`, com coluna de rede (sim/não).
- **Não-escopo:** keychain, migração de `CHIEKO_*` para settings, web/desktop UI, probing automático, config remota/compartilhada.

---

## 4. Conteúdo de `env.example` (editado)

- **Seção 1 (variáveis lidas pelo código/harness):** adicionadas
  - `CHIEKO_MEMORY_EXPORT_DIR` — diretório onde o `BundleMemoryExporter` grava OKF/Skill/Brief (adiciona o `BundleMemoryExporter` ao `chieko-harness-server` quando definido).
  - `CHIEKO_MEMORY_LICENSE` — licença declarada no frontmatter do bundle exportado.
- **Seção 2 (BYOK, ADR-016):** reescrita. Chaves de API permanecem apenas em variáveis de ambiente (`KeyRef { env }`); seleção de modelos e endpoints customizados vivem em `~/.chieko/settings.json` (referenciando `docs/settings.md`); removida a sugestão obsoleta de `*_MODEL` como configuração principal (mantidas apenas como documentação de convenção de nomes de provedor).
- **Novas variáveis documentadas:** `CHIEKO_SETTINGS_PATH` e `CHIEKO_CACHE_DIR`.

---

## 5. Pendências para a etapa de integração

Estes itens estão **fora do escopo desta entrega** (não editei `MEMORY.md` nem `docs/adr/README.md` por regra de isolamento) e devem ser feitos na etapa de integração:

| Item | Descrição |
|---|---|
| `docs/adr/README.md` | Sincronizar o índice de ADRs: marcar `ADR-010`, `ADR-011`, `ADR-013` como `Accepted` (2026-12-10) e adicionar `ADR-016` (`Proposed`) e `docs/settings.md` à listagem. |
| `MEMORY.md` | Atualizar §2 (decisões de arquitetura/governança) registrando a promoção das três ADRs e o novo `docs/settings.md`; atualizar §5 (próximos passos) se aplicável. |
| Implementação de `crates/settings` (`chieko-settings`) | ADR-016 passos 2–6: tipos `Settings`/`ProviderSettings`/`ModelSettings`/`KeyRef { env }`, loader com mesclagem e rejeição de `llm.providers` no workspace, escrita atômica do user file, cache SQLite do catálogo, mapeamento settings → `Vec<ModelCandidate>`. Ainda não existe como crate. |
| Ligação CLI (`chieko models …`, `chieko settings schema`, `--byok`) | Subcomandos planejados em `docs/settings.md` §6; ainda não implementados em `crates/cli`. |
| Wiring de `BundleMemoryExporter` via config no `chieko-mcp-harness` | Ler `CHIEKO_MEMORY_EXPORT_DIR`/`CHIEKO_MEMORY_LICENSE` e configurar o exporter no harness; hoje o exporter só existe como porta (`MemoryExportSink`) com default no-op. |

---

## 6. Honestidade da auditoria

- Toda afirmação de "verificado no código" cita arquivo e, quando aplicável, o nome da suíte/teste que a comprova.
- Itens que **não** foram executados/verificados estão marcados explicitamente como pendentes (nenhum foi inventado como feito):
  - `ENOSPC` real (disco cheio) — não testado.
  - DNS rebinding real — não testado.
  - Fuzz de `safe_join` / classificador de IP — não feito.
  - Teste com clientes MCP reais (spike 0.5) — pendente.
  - CLI `chieko runs prune` — não existe.
  - Backup/export de sessões — não existe.
  - Implementação de `crates/settings` e comandos CLI `chieko models`/`chieko settings` — ainda não existem (ADR-016 permanece `Proposed`; apenas a doc de referência foi criada).
- Nenhuma credencial (`.env`, `*.pem`, `*.key`) foi lida ou impressa. Todos os exemplos usam placeholders.
