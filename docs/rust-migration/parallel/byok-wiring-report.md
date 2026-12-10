# Relatório — wiring BYOK (`kit-llm` + `kit-router` no executor) e `open_async` no harness

Data: 2026-12-09 · `rustc 1.100.1`, edition 2024, sem `unsafe` · Build isolado:
`CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-byok`, sempre `-p chieko-executor -p chieko-mcp-harness`.
Escopo editado: `crates/executor/**`, `crates/mcp-harness/**` e este arquivo. **Nada commitado.**

## Resumo

1. **Harness sem E/S síncrona no runtime**: `chieko-mcp-harness` abre o SQLite em `spawn_blocking` e lê o
   log com `HarnessDriver::open_async`; a gravação do relatório (`VaultPersister`) roda em `spawn_blocking`.
   A limitação "acesso ao SQLite síncrono" foi removida da doc de `crates/mcp-harness/src/lib.rs`. Os **8
   testes** do harness seguem verdes.
2. **Modo BYOK** em `crates/executor/src/byok.rs`: `LlmRouter` (`RoutePolicy` + providers `kit-llm` +
   cooldown/retry/fallback com relógio injetável), `ByokRunner` (resolve as tarefas do `HarnessDriver`
   existente: `Search` via `Searcher`, `Llm` via roteador), checagens programáticas no relatório e
   `RubricJudge` opcional só como **avaliação** do relatório final. `HarnessDriver` e `ResearchMachine`
   **não mudaram de API** (só a chamada interna `persist` → `persist_async`).
3. **`ProviderError::Blocked` é não-retryável e não-fallback**: `classify` → `ErrorClass::PolicyDenied`
   (aborto no `RoutePolicy`, sem cooldown), e o `LlmRouter` ainda corta no primeiro bloqueio antes de
   consultar a política de novo. O `ByokRunner` trata como **fatal**: não vira `EffectFailed`, então a
   máquina não gasta retries; o run fica no passo atual e pode ser retomado com `resume`.

## Arquivos alterados / criados

| Arquivo | Mudança |
|---|---|
| `crates/executor/Cargo.toml` | + `kit-llm = { path = "../kit/llm" }`, `kit-router = { path = "../kit/router" }`; `tokio` ganhou a feature `time` (espera de backoff/cooldown do `SystemClock`); em `[dev-dependencies]`, o `tokio` ganhou `rt-multi-thread` (revisão; só testes). |
| `crates/executor/src/persist.rs` | `Persister::persist_async` (método com padrão = `persist` na thread atual, mantém compatibilidade com persisters existentes, inclusive `&Recorder` dos testes); `persist_off_thread` (helper `spawn_blocking`, panic → `Err`); `OffThread<P>`; `VaultPersister` sobrescreve `persist_async` para `spawn_blocking`. 3 testes novos. |
| `crates/executor/src/driver.rs` | `run_own` chama `persist_async(...).await`; doc de limites atualizada. |
| `crates/executor/src/lib.rs` | `pub mod byok`; reexporta `OffThread`, `persist_off_thread`; doc do modo BYOK. |
| `crates/executor/src/byok.rs` (**novo**) | `classify`, `Clock`/`SystemClock`, `ByokProvider` (enum OpenAI/Gemini/Anthropic sem `dyn`), `Prompt` + `research_prompt`/`judge_prompt` + schemas estritos (`additionalProperties: false`), `extract_json`, `LlmRouter`, `ByokError` (`is_fatal`), `JudgeConfig`/`evaluate_judge_reply`/`JudgeReport`/`Evaluation`, `Searcher`, `StepRecord`, `ByokOutcome`, `ByokRunner` (`run`/`resume`). 4 testes unitários. |
| `crates/executor/tests/byok.rs` (**novo**) | 21 testes de integração locais (provider/relógio/fetcher/busca falsos; sem rede). 19 na entrega + 2 na revisão (ver "Revisão"). |
| `crates/mcp-harness/src/lib.rs` | `open_driver`/`slot`/`new_slot` agora `async`; `RunStore::open` em `spawn_blocking` + `HarnessDriver::open_async`; capacidade checada antes da E/S **e** de novo na inserção (sem segurar o lock da tabela durante `await`); `ensure_capacity` extraído; doc do módulo atualizada. |

`Cargo.lock` mudou por causa das 2 dependências novas do `chieko-executor` (as demais mudanças no lock —
`chieko-article-generator`, `chieko-knowledge-graph`, `petgraph`, deps do `chieko-cli` — são de outros
agentes trabalhando em paralelo).

## Comportamento do roteamento (decisões)

- **Escolha**: `RoutePolicy::v1().decide` sobre um `RouteContext` montado a cada tentativa (tarefa do
  prompt, privacidade, tokens estimados = bytes/4, teto de saída, orçamento, cooldowns, história, `now_ms`
  do `Clock`). `model` da requisição = `candidate.model`.
- **Formato de saída** pelas capabilities **declaradas** no provider (`kit-llm`): `JsonSchema{strict}`
  só com `json_schema_strict = Supported`; `Json` com `json_mode`; senão `Text` + `extract_json`.
  `Unknown` nunca liga recurso estrito (o adapter recusaria com `Unsupported`).
- **Falha retryável** (`RateLimited`/`Server`/`Transport`/`Timeout`/408): `register_failure` abre cooldown
  (`backon`, sem jitter) e o próximo `decide` faz failover. Se **nenhum** candidato está disponível só
  por cooldown, o roteador espera o menor cooldown (até `max_wait_ms`, padrão 120 s, e no máximo
  `HARD_MAX_ATTEMPTS` esperas) e tenta de novo (`RetrySameCandidate`). `Retry-After` entra pelo
  `retry_after_ms` e vira um piso (`not_before`) para repetir o mesmo candidato.
- Observação sobre o `kit-router`: como `register_failure` abre cooldown já na 1ª falha retryável, o
  "retry no mesmo candidato" do `RoutePolicy` só acontece **depois do cooldown** (30 s por padrão), nunca
  após o backoff curto de 500 ms. Documentado e testado; mudar isso é decisão do `kit-router` (fora do escopo).
- **Aborto** (`BadRequest`/`Config` → `BadRequest`, `Protocol` → `Contract`, `Unsupported`/`Provider` →
  `Unknown`, `Blocked` → `PolicyDenied`): sem fallback (padrões do `FallbackPolicy`).
- **Orçamento**: cada sucesso desconta o custo **máximo estimado** da decisão (conservador; o uso real
  em tokens não é usado).
- **Runner**: saída não-JSON, relatório que falha nas checagens programáticas (`citations.bounds`,
  `output.size`) e rota sem candidato/tentativas esgotadas viram `Submission::Error` → a **máquina**
  decide o retry (novo `task_id`). Fatais (propagados): `Exec`, `Blocked`, `Route::Aborted`, `Config`,
  `StepLimit` (padrão 500 passos), `Stuck`.
- **Judge**: só depois de `Done`, roteado com `TaskKind::Judge`; `JudgeVerdict::parse_strict` +
  `evaluate`. JSON inválido → `JudgeReport::Invalid(JudgeError)` explícito; `Evaluation.accepted` exige
  checagens OK **e** judge `Evaluated`/`accepted` (judge inválido ou indisponível reprova). O judge nunca
  submete nada ao driver nem altera o relatório gravado.

## Comandos executados e saída (resumida, real)

| Comando | Resultado |
|---|---|
| `cargo test -p chieko-executor -p chieko-mcp-harness` (antes de editar, linha de base) | **não rodou**: `failed to load manifest for workspace member crates/graph` (outro agente criando o crate sem `src/`). Rodou depois que o `src/` apareceu. |
| `cargo build -p chieko-executor -p chieko-mcp-harness --all-targets` (1ª) | 2 erros meus: bound `F: Fetcher` faltando em `ensure_capacity`; *partial move* em teste. Corrigidos. |
| `cargo test -p chieko-executor -p chieko-mcp-harness` | executor lib **25 passed**, `tests/byok.rs` **19 passed**, harness **8 passed**; 0 falhas, 0 ignorados. |
| Mutação 1: `ByokError::is_fatal` devolvendo `false` para `Blocked` | 2 testes falharam (`blocked_is_neither_…`, `blocked_stops_the_run_…`); revertido. |
| Mutação 2: remover o corte de `Blocked` em `LlmRouter::call` | os mesmos 2 testes falharam; revertido. |
| `cargo fmt -p chieko-executor -p chieko-mcp-harness -- --check` (1ª) | diferenças só de formatação nos meus arquivos → `cargo fmt -p …` aplicado; 2ª checagem: sem saída, exit 0. |
| `cargo clippy -p chieko-executor -p chieko-mcp-harness --all-targets -- -D warnings` (1ª) | 15 erros em `tests/byok.rs` (`unwrap`/`panic` em dublês fora de `#[test]`, `manual_async_fn`). Corrigido com `#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` no arquivo de teste (mesma convenção de `crates/web/tests/binary.rs`) e `async fn stream`. 2ª execução: `Finished`, sem avisos. |
| `cargo test …` (rodada final, após fmt/clippy) | **25 + 19 + 8 passed**, 0 falhas. |
| `bash scripts/check-kit-independence.sh` | `OK: nenhum kit-* depende de chieko-*.` |
| **Revisão** — `cargo fmt … -- --check` (após 2 testes novos) | diferenças de formatação no teste novo → `cargo fmt -p …`; 2ª checagem sem saída. |
| **Revisão** — `cargo clippy … --all-targets -- -D warnings` | `Finished`, sem avisos. |
| **Revisão** — `cargo test -p chieko-executor -p chieko-mcp-harness` | executor lib **25 passed**, `tests/byok.rs` **21 passed**, harness **8 passed**; 0 falhas, 0 ignorados. |

### Testes novos (o que cada grupo cobre)

- **Seleção de rota** (`route_policy_picks_…`, `local_only_never_calls_a_cloud_…`,
  `budget_is_charged_…`, `output_format_follows_declared_capabilities_…`).
- **Cooldown/retry/fallback** (`rate_limit_opens_a_cooldown_and_fails_over_…`,
  `a_single_candidate_waits_out_its_cooldown_then_retries_…`, `a_cooldown_longer_than_max_wait_…`,
  `persistent_transient_failures_terminate_within_the_policy_attempt_limit`, `bad_request_aborts_without_fallback`).
- **`Blocked`** (`blocked_is_neither_retried_nor_failed_over_nor_cooled_down`,
  `the_route_policy_itself_aborts_after_a_blocked_attempt`, `a_real_adapter_pointed_at_loopback_is_blocked_before_any_socket`
  — `AnthropicAdapter` real com `http://127.0.0.1:9`, recusado na construção, sem socket;
  unitários `blocked_is_policy_denied_…` e `classification_table`).
- **Judge** (`judge_verdict_is_evaluated_deterministically_and_invalid_json_is_an_explicit_error`,
  `an_invalid_judge_reply_fails_the_evaluation_explicitly_but_keeps_the_saved_report`).
- **Laço ponta a ponta** (`byok_loop_runs_a_whole_research_end_to_end_and_judges_the_report`: busca → 2
  fetches → gap_check com 429 + failover → síntese → persist → judge;
  `a_report_citing_a_missing_source_is_rejected_by_the_checks_…`; `non_json_output_becomes_a_machine_retry_…`;
  `blocked_stops_the_run_without_spending_machine_retries_and_it_can_resume`;
  `a_failing_search_is_submitted_as_an_error_and_the_machine_gives_up_by_its_own_budget`).
- **Persistência fora da thread** (`off_thread_runs_persist_outside_the_async_thread`,
  `a_panicking_persister_becomes_an_error`, `vault_persister_async_path_writes_the_same_item`).

## O que NÃO foi feito / verificado

| Item | Status |
|---|---|
| Chamadas LLM reais (OpenAI/Gemini/Anthropic) | **Não verificado.** Nenhuma chamada de rede; nenhum prompt foi calibrado com modelo real; nenhuma chave lida. |
| `ByokProvider` (enum dos 3 adapters) | Verificado sem rede (revisão): `id`/`capabilities`/`request_for` delegam para `OpenAiWireAdapter` e `AnthropicAdapter` reais, e o `Debug` não vaza a chave. **Não verificado:** `complete`/`stream` por ele e a variante `Gemini`. |
| `Blocked` em tempo de chamada com adapter real (DNS resolvendo para IP privado) | **Não verificado aqui** (exigiria DNS real); coberto só com provider falso. Os testes do próprio `kit-llm` não foram re-executados. |
| `SystemClock` | **Não testado** (os testes usam relógio falso; nenhum teste dorme de verdade). |
| Harness: abertura do log fora da thread do runtime | Implementado e coberto **por inspeção**; os 8 testes passam, mas **nenhum teste novo** prova a thread (o `RunStore` é o `SqliteEventStore` concreto). O `driver` já tinha o teste `event_log_io_runs_off_the_async_thread` para `open_async`. |
| Binário `chieko-harness-server` por stdio após a mudança | **Não executado** (só a suíte de testes do crate). |
| `Send` dos futuros do `ByokRunner` em runtime multi-thread | Verificado na revisão para os tipos de teste: o run inteiro roda em `tokio::spawn` num runtime `multi_thread` e chega a `Done`. Com `SqliteEventStore`/`VaultPersister` **não verificado** (mesmos bounds, sem teste). |
| Wiring no `chieko-cli` (`chieko research --byok`) / `chieko-web` / configuração de chaves por env | **Não feito** (fora do escopo permitido: `crates/cli/**` proibido). |
| Persistir cooldowns entre execuções / no log de eventos; gravar `RouteTrace` no `EventStore` | **Não feito** (o trace fica em `StepRecord`/`RoutedReply` em memória). |
| Calibração humana do `RubricJudge` | **Não feita.** |
| Revalidação com `--workspace` | **Não feita** (instrução: só `-p`). |

## Revisão (2ª passada)

Itens conferidos no código, sem mudança necessária:

- `LlmRequest.metadata` (onde vai o rótulo `chieko.task`) é documentado no `kit-llm` como "NÃO enviado
  ao provider", e nenhum adapter o serializa (busca por `metadata` em `crates/kit/llm/src`).
- Saída da LLM com JSON no formato errado (ex.: sem `need_more`) é recusada pelo próprio redutor da
  `ResearchMachine` (`EffectFailed`, teste `invalid_llm_output_is_retried_then_fails` no crate
  `chieko-research`). O BYOK não precisa revalidar o schema quando o provider só oferece texto.
- Só `chieko-mcp-harness` depende de `chieko-executor`; o método novo `Persister::persist_async` tem
  implementação padrão, então nenhum `Persister` existente precisa mudar.
- `kit-llm`/`kit-router` não estão em `[workspace.dependencies]`, então a dependência por `path` é
  a única forma possível sem editar o `Cargo.toml` da raiz.
- No harness, a corrida "duas chamadas retomam o mesmo `run_id` ao mesmo tempo" é a mesma de antes
  (`entry().or_insert`: fica o primeiro driver). Abrir o log agora tem um `.await` no meio, o que
  aumenta a janela, mas o resultado continua correto.

Acrescentado na revisão:

- `crates/executor/tests/byok.rs`: `byok_provider_delegates_to_the_real_kit_llm_adapters_without_network`
  e `the_byok_run_is_send_and_completes_on_a_multi_thread_runtime`.
- `crates/executor/Cargo.toml`: feature `rt-multi-thread` no `tokio` de **dev-dependencies** (só testes).

Decisão registrada para o dono avaliar: `Route::Aborted` é fatal no runner. Isso inclui `Protocol`
(→ `Contract`) e `BadRequest`, além de `Blocked`. Uma resposta malformada do provider para o run em
vez de gastar retries da máquina. O run continua retomável com `resume`.

## Pendências

1. CLI/Web: expor o modo BYOK (`ByokRunner` + `HarnessDriver::open_async` + `SqliteEventStore`), ler chaves
   por env/keychain para montar `ByokProvider`, implementar um `Searcher` real (hoje só há o trait).
2. Teste com LLM real (chave do dono) e fixtures gravadas para os prompts de `gap_check`/`synthesis`/`judge`.
3. Decidir no `kit-router` se "retry no mesmo candidato" deve acontecer antes do cooldown (hoje o cooldown
   começa na 1ª falha retryável).
4. Gravar `RouteDecision`/`RouteTrace` e `Evaluation` no log (auditoria ADR-014 R4/R6) e persistir cooldowns.
5. Teste do binário `chieko-harness-server` por stdio após esta mudança; atualizar `MEMORY.md` §1/§2.7
   (limitação "`Persister::persist` e `HarnessDriver::open` seguem síncronos" — não editado por instrução).
6. ADR-009/ADR-014: registrar o wiring (ainda `Proposed`; o gate de LLM real continua aberto).
