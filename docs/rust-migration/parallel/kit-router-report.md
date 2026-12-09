# Relatório — crate `kit-router` (ADR-014 R4/R5)

> **Escopo autorizado:** apenas `crates/kit/router/**` e este arquivo. Nenhum `git
> commit`/`push`/`stash`/`reset`. Não editei `Cargo.toml` da raiz, `MEMORY.md`, `crates/kit/llm`,
> `crates/kit/memory-export` nem qualquer outro crate.
> **Data:** 2026-12-09 · `rustc 1.100.1`, edition 2024, sem `unsafe`.
> **Build isolado:** `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-router`,
> sempre `cargo … -p kit-router` (nunca `--workspace`).

## 1. Estado de partida (importante)

`crates/kit/router/` **já existia como trabalho não commitado** nesta árvore quando comecei
(`Cargo.toml`, `src/lib.rs` de 5 linhas com `//! kit-router (em construção)`, `src/model.rs`,
`src/fallback.rs`, `src/cooldown.rs`). Preservei e terminei esses arquivos em vez de reescrever do
zero, porque `model.rs`/`fallback.rs` já modelavam o que a tarefa pedia (custos em micro-unidades,
`PrivacyClass::LocalOnly`, `AttemptRecord`/`ErrorClass`, `FallbackSpec`).

**Bug real encontrado e corrigido nesse código prévio:** `BackoffSpec::delay_ms` usava
`ExponentialBuilder::default().without_max_times()` + `schedule.nth(step)`; com `step = u32::MAX`
o `nth` iterava bilhões de passos e o teste `backoff_grows_and_is_capped` levava **61,12 s** (medi
antes: `cargo test -p kit-router` → `finished in 61.12`). Agora o agendador é limitado
(`.with_max_times(HARD_MAX_ATTEMPTS)`, `step` clampado) e o mesmo teste roda em **0,00 s** — é a
parte "fallback sempre termina" do cálculo de backoff.

## 2. Arquivos

### Criados por mim

| Arquivo | Conteúdo |
|---|---|
| `crates/kit/router/src/policy.rs` | `RoutePolicy` v1: `POLICY_VERSION = "kit-router/v1"`, `RouteDecision`, `RouteTrace`, `RouteReason`, `RejectReason`, `RejectedCandidate`, `RouteError`; `decide()` puro; `register_failure()`/`register_success()` (cooldown + espera com `backon`, `Retry-After` vence) |
| `crates/kit/router/src/eval.rs` | Checagens programáticas (`check_citations`, `check_urls`, `check_json`, `check_size`, `citation_numbers`, `run_programmatic_checks`) + contrato de judge (`Rubric`, `RubricCriterion`/`RubricCriteria`, `SafetyLabel`, `CriterionScore`, `JudgeVerdict::parse_strict`, `JudgeThresholds`, `EvaluationOutcome`, `JudgeError`) |
| `crates/kit/router/tests/properties.rs` | 7 testes `proptest` (256/128 casos) das invariantes + terminação + determinismo |
| `crates/kit/router/tests/serialization.rs` | 4 goldens de serialização (JSON pinado de `RouteDecision`, ausência de campos tipo segredo, `CooldownState`/`AttemptRecord`, `JudgeVerdict` round-trip + `overall` calculado) |
| `crates/kit/router/tests/hardening.rs` | **17 verificações de endurecimento** (rodada 2): pureza estática via `include_str!` (sem `unsafe`/`std::net`/`std::env`/`tokio`/`reqwest` e sem `HashMap`/`HashSet`), deps puras no manifesto, fuzz `proptest` do `parse_strict`, enumeração exaustiva das invariantes, monotonicidade do gate, limites exatos de orçamento, formatos não canônicos e entradas degeneradas |

### Completados/alterados (pré-existentes)

| Arquivo | Mudança |
|---|---|
| `src/lib.rs` | Documentação do contrato + `#![deny(missing_docs)]` + re-exports públicos + doctest |
| `src/fallback.rs` | Correção do hang de 61 s em `BackoffSpec::delay_ms` (§1) |
| `src/cooldown.rs` | 3 testes (`is_active` no limite, `upsert` idempotente/ordenado, `record_success`) |
| `src/model.rs` | Sem mudança (revisado: `Locality`/`PrivacyClass` sem default para cloud/local, custo saturado) |
| `Cargo.toml` | Sem mudança minha (ver §3) |

## 3. Dependências

`Cargo.toml` do crate (já estava assim; **não** editei a raiz):

```toml
[dependencies]
backon = { version = "1.7", default-features = false }
serde.workspace = true
serde_json.workspace = true
thiserror.workspace = true
url.workspace = true

[dev-dependencies]
proptest = "1.12"
```

- `backon` e `proptest` têm **versão explícita** no crate (não estão em `[workspace.dependencies]`),
  como pedido. `serde`/`serde_json`/`thiserror`/`url` usam `workspace = true` e já existiam na raiz.
- Zero I/O: `url` só faz parsing; não há `reqwest`/`tokio`/`std::net`/leitura de ambiente aqui.
- `Cargo.lock` da raiz foi atualizado pelo próprio Cargo ao resolver `backon`/`proptest` (arquivo
  gerado; já aparecia modificado por outros agentes antes de eu começar — não editei à mão).

## 4. Desenho (o que a política faz)

`RoutePolicy::decide(&RouteContext) -> Result<RouteDecision, RouteError>`, ordem exata:

1. `history.len() >= effective_max_attempts()` → `AttemptsExhausted`;
2. última falha com `FallbackPolicy::is_abort` (400/403/policy/contract/unknown por padrão) →
   `Aborted` (não troca de modelo);
3. filtros rígidos por candidato, registrados em `RouteTrace::rejected`:
   `Disabled` → `TaskNotSupported` → `MissingCapability` → **`PrivacyForbidden`** (`LocalOnly` ×
   `Cloud`, sem configuração que contorne) → `ContextTooSmall` → `CoolingDown` →
   `OverBudget` (`estimado > budget_remaining_micros`) → `OverLatency` → `RetriesExhausted`
   (repetição só para falhas transitórias e dentro de `max_retries_per_candidate`);
4. ordenação total determinística `(priority, custo estimado, latência p95, id)`;
5. sem elegíveis → `NoEligibleCandidate { trace }`; senão devolve candidato + `RouteReason`
   (`FirstAttempt` / `RetrySameCandidate` / `Failover`) + custo/latência estimados + trilha.

`RouteTrace` é ordenada por `(candidate_id, reason)` — permutar os candidatos de entrada não muda
a decisão **nem** a trilha (testado por propriedade). Nenhum campo da decisão contém endpoint,
header ou chave: o teste `serialized_decision_contains_no_secret_like_fields` varre o JSON por
`api_key`/`authorization`/`bearer`/`secret`/`token`/…

Avaliação híbrida:

- **Programática** (determinística, sem rede): citações `[n]` (ignora `[[wikilink]]`, exige ≥ 1 e
  todas em `1..=source_count`), URLs absolutas válidas via `url`, JSON válido com teto de bytes,
  tamanho da saída.
- **Judge**: `JudgeVerdict::parse_strict(raw, &Rubric)` — `serde(deny_unknown_fields)` + validação
  semântica. Erros distintos e explícitos: `InvalidJson`, `Schema`, `InvalidRubric`,
  `RubricVersionMismatch`, `MissingCriterion`, `DuplicateCriterion`, `UnknownCriterion`,
  `ScoreOutOfRange`, `InvalidRationale`. **JSON inválido nunca vira nota.** `overall` é
  *calculado* (média ponderada dos critérios/`weight_milli`); se o judge mandar `overall`, ele só é
  validado em faixa e não é usado como gate. `safety` é enum `pass|fail`; `safety=fail` reprova
  independentemente dos escores. A decisão final é `EvaluationOutcome` derivado de
  `JudgeThresholds` (dado, não texto).

## 5. Comandos executados e saída

Todos com `export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-kit-router`:

```
cargo build -p kit-router                      → Finished dev
cargo fmt -p kit-router -- --check             → exit 0 (sem diffs)
cargo clippy -p kit-router --all-targets -- -D warnings
                                               → Finished, 0 warnings, 0 errors
cargo test -p kit-router
    lib tests          → 31 passed; 0 failed
    tests/hardening    → 17 passed; 0 failed   (rodada 2)
    tests/properties   →  7 passed; 0 failed
    tests/serialization→  4 passed; 0 failed
    Doc-tests          →  1 passed; 0 failed
bash scripts/check-kit-independence.sh         → OK: nenhum kit-* depende de chieko-*
```

Total: **60 testes** (31 unit + 17 hardening + 7 property + 4 golden + 1 doctest), todos verdes.

Verificação pontual do bug de backoff:

```
cargo test -p kit-router --lib backoff_grows_and_is_capped
    → test result: ok. 1 passed; finished in 0.00s   (antes: 61.12s)
```

Cobertura das invariantes pedidas (todas por `proptest`):

| Invariante | Teste |
|---|---|
| "nunca excede o orçamento" | `decision_never_exceeds_budget` (recomputa o custo e compara com `budget_remaining_micros` e `max_latency_ms`) |
| "local-only nunca vai para cloud" | `local_only_never_selects_cloud` (+ unitário `local_only_*`) |
| "fallback sempre termina" | `fallback_always_terminates` (laço simulado ≤ `effective_max_attempts()`) + `default_fallback_policy_has_bounded_attempts` |
| "serialização determinística" | `decision_serializes_deterministically`, `decision_is_independent_of_candidate_order`, goldens pinados em `tests/serialization.rs` |
| "JSON inválido nunca é nota" | `corrupted_judge_json_is_never_a_score` (truncamento/scores fora de faixa) |

## 6. O que NÃO foi feito / não verificado

- **Sem integração com `kit-llm`/`chieko-executor`**: o crate é puro e não foi plugado no
  `Effect::CallLlm`. Nenhum adapter real chama `decide()`, então a política não foi exercitada com
  tráfego real nem com respostas de provedor reais.
- **`JudgeVerdict` não foi calibrado**: nenhum caso humano rotulado, nenhuma métrica de concordância
  (Spearman/kappa). `JudgeThresholds::default()` (0,7) é um chute documentado, não um valor medido.
- **`Rubric`/schema JSON**: a validação é a do `serde` + checagens manuais; **não** há JSON Schema
  formal nem `jsonschema` crate, portanto nada do lado do prompt do judge foi testado contra um LLM
  real. Campos extras são rejeitados (`deny_unknown_fields`), o que pode ser mais estrito do que um
  judge real devolve — decisão deliberada, mas não validada com modelos reais.
- **`safety` como enum**: um judge que devolva `"safety": "unknown"` gera `JudgeError::Schema`
  (não há estado "desconhecido"), então isso reprova em vez de graduar. Não verificado com judge real.
- **`check_urls` exige ≥ 1 URL**: adequado a relatório de pesquisa, agressivo para saídas de código;
  não parametrizado.
- **Secrets**: o `RouteTrace` não tem onde carregar chave por desenho e há teste varrendo o JSON, mas
  não fiz auditoria de `Debug` de tipos externos (não há tipos externos expostos).
- **MSRV**: não medida (toolchain local 1.100.1); `let`-chains (`if let … && …`) exigem Rust ≥ 1.88.
- **`Cargo.lock`**: atualizado pelo Cargo; não revisado linha a linha (inclui entradas criadas por
  outros agentes).
- **Nada rodado no workspace inteiro** (`--workspace`, `cargo test --all`) por restrição explícita.

## 7. Pendências

1. **Integrar** `RoutePolicy` no caminho `Effect::CallLlm` (ADR-008/009) e persistir
   `RouteDecision`/`RouteTrace` no log de eventos (o log atual de pesquisa não tem evento de rota).
2. **Ligar `register_failure`/`register_success`** a quem realmente chama o provider; hoje o estado
   de cooldown é passado pelo chamador e não é persistido.
3. **Calibrar** `JudgeThresholds` e os pesos da rubric contra o corpus Chieko (research §4.2);
   registrar `rubric_version` e `judge_model` em cada veredito gravado.
4. **Decidir** se `deny_unknown_fields` fica (mais seguro, menos tolerante) e se campos extras do
   judge devem ser preservados em `extra: Map<String, Value>` para auditoria.
5. **Property test de DNS/limites** não se aplica aqui (crate sem I/O); se a integração adicionar
   callbacks async, os testes de terminação precisam ser refeitos com tempo real/`tokio::time`.
6. **Registrar** a mudança de comportamento do backoff limitado (não é mudança de contrato público,
   mas afeta valores de espera para `step > 15`).

## 8. Verificação adicional (rodada 2) — o que saiu de "não verificado"

Rodei as verificações que **não** dependem de LLM, credenciais ou corpus humano. Duas delas
acharam defeitos reais, corrigidos:

| # | Verificação | Como | Resultado |
|---|---|---|---|
| 1 | **Pureza estática** (sem I/O, rede, relógio, ambiente, `unsafe`) | `include_str!` das 6 fontes dentro de `tests/hardening.rs`, procurando `unsafe`, `std::net`, `std::env`, `std::fs`, `std::process`, `tokio`, `reqwest`, `hyper`, `async_std` | ✅ passou |
| 2 | **Determinismo sem ordem de hash** | mesma varredura procurando `HashMap`, `HashSet`, `SystemTime`, `Instant::now` | ✅ passou (só `BTreeSet`/`Vec` ordenado) |
| 3 | **Dependências puras** | parse do `Cargo.toml` embedado: só `backon`/`serde`/`serde_json`/`thiserror`/`url`/`proptest`; proíbe `reqwest`, `tokio`, `chieko-*`, `kit-llm` | ✅ passou — **achado 1**: o teste inicial não normalizava `serde.workspace`, corrigido no teste |
| 4 | **Fuzz do contrato do judge** | `proptest` com 512 textos arbitrários + 512 objetos JSON (chave extra, score fora de faixa) | ✅ nunca entra em pânico; chave extra ⇒ `JudgeError::Schema`, nunca nota |
| 5 | **Invariantes por enumeração exaustiva** | 2 privacidades × 5 orçamentos × 4 tetos de latência × 3 candidates iguais em cooldown | ✅ privacidade rígida, cooldown respeitado, custo ≤ orçamento e latência ≤ teto em **todos** os 40 casos |
| 6 | **Fronteira exata do orçamento** | `budget = custo` aceita; `budget = custo − 1` recusa; monotonicidade do estimador com entradas absurdas | ✅ passou |
| 7 | **Monotonicidade do gate** | `proptest`: `min_overall` maior nunca aprova o que reprovava (e vice-versa) | ✅ passou |
| 8 | **Formatos não canônicos** | JSON ilustrativo do research §4.2 (critérios no topo) e `safety: "unknown"` | ✅ `JudgeError::Schema` explícito — não há "aprovação por aproximação" |
| 9 | **Números não finitos** | `1e400`, `-1e400`, `overall = -0.5` | ✅ erro explícito |
| 10 | **Verificadores degenerados** | `citation_numbers` em `[[1]]`, `[1,2]`, `[1-3]`, `[]`, `[ 1 ]`; `check_urls` em `http://`, porta 99999, `javascript:` | ✅ passou após corrigir o scanner |
| 11 | **Crate consumível fora do workspace** | crate descartável em `/tmp/kit-router-consumer` com `kit-router = { path = … }`, exercitando `decide` + `parse_strict` + `evaluate` | ✅ compila e roda (`version.workspace = true` resolve pelo workspace que envolve o path) |
| 12 | **Determinismo entre processos** | dois `cargo run` do consumidor, `diff` das saídas | ✅ bytes idênticos |

### Defeitos reais encontrados por esta rodada

(a) **Bug real no scanner de citações**: `[[1]]` (wikilink Obsidian) era contado como citação `[1]`.
Corrigido em `citation_numbers` (ignora `[` precedido de outro `[`) e coberto por teste.
(b) **`deny_unknown_fields` confirmado como estrito**: o formato ilustrativo do research doc é
rejeitado com `Schema` — decisão registrada em §7.4, agora com prova em teste.

### Continua NÃO verificado (honestamente)

- **Judge com LLM real / calibração humana**: sem corpus rotulado e sem credenciais (proibido
  ler/gravar credenciais), `JudgeThresholds::default()` (0,7) e os pesos da rubric seguem sendo
  valores escolhidos por mim, não medidos.
- **MSRV**: só há `stable`/`1.100.1` instalados; não compilei com 1.88. Auditoria por leitura:
  o crate usa `let`-chains (`if let … && …`, estabilizadas em 1.88) e edition 2024 — por isso a
  MSRV **mínima plausível é 1.88**, mas isso não foi comprovado por compilação.
- **Integração com `kit-llm`/`executor`**: exigiria editar outros crates (fora do escopo
  autorizado), então segue pendente em §7.1.
- **JSON Schema formal**: a validação é `serde` + checagens manuais; nenhum schema foi comparado
  com a saída de um judge real.

## 9. Reexecução independente (outra sessão, 2026-12-09)

Uma segunda sessão recebeu a mesma tarefa, começou a escrever `Cargo.toml`/`model.rs`/`cooldown.rs`/
`fallback.rs`/`lib.rs` e, ao notar que os arquivos tinham mudado no disco, **parou de escrever** e
não sobrescreveu `policy.rs`, `eval.rs` nem `tests/*` (sem reescrever o trabalho existente). Só
validou o estado do disco, com `CARGO_TARGET_DIR=…/target-kit-router`:

```
cargo test -p kit-router   → lib 31 ok · hardening 17 ok · properties 7 ok · serialization 4 ok · doctest 1 ok
cargo fmt -p kit-router -- --check                           → sem diffs
cargo clippy -p kit-router --all-targets -- -D warnings      → Finished, 0 warnings
bash scripts/check-kit-independence.sh                       → OK
```

Os números coincidem com a §5. Não revisei o código de `policy.rs`/`eval.rs` linha a linha: só
confirmei a presença de `decide`, `parse_strict`, `check_*`, o uso de `backon` em `fallback.rs` e o
alias `RubricCriteria`. Os itens da §6 continuam não verificados.
