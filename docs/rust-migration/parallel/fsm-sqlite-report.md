# Tarefa B — `kit-fsm-sqlite` (backend SQLite do log de eventos)

Data: 2026-12-09 · Agent: tarefa B (`fsm-sqlite`) · Branch/commit: nenhum (sem commit, conforme instrução).

## 1. O que foi feito

Crate novo `crates/kit/fsm-sqlite` (pacote `kit-fsm-sqlite`, camada `kit-*`), que implementa
`kit_fsm::EventStore` sobre SQLite:

| Arquivo | Conteúdo |
|---|---|
| `crates/kit/fsm-sqlite/Cargo.toml` | pacote + deps (todas via `[workspace.dependencies]`) |
| `crates/kit/fsm-sqlite/src/lib.rs` | `SqliteEventStore` (`open`, `open_in_memory`, `list_runs`, `event_count`, `EventStore`), DDL, `SCHEMA_VERSION`, 4 testes unitários |
| `crates/kit/fsm-sqlite/tests/event_store.rs` | 5 testes de arquivo: persistência, isolamento, concorrência, corrupção, criação de diretórios |
| `crates/kit/fsm-sqlite/tests/fsm_run.rs` | 4 testes de integração com `kit_fsm::Run` e uma `Machine` mínima (`Demo`: `Idle → Working(n) → Done`) definida no próprio teste |
| `crates/kit/fsm-sqlite/README.md` | exemplo de uso + garantias + notas |
| `docs/rust-migration/parallel/fsm-sqlite-report.md` | este relatório (diretório `parallel/` criado agora) |

### Comportamento implementado

- `open(path)`: cria o diretório pai se faltar; `busy_timeout = 5000 ms`;
  `journal_mode = WAL` (via `pragma_update_and_check`, mesmo padrão de `chieko-store::db::Db::open`);
  `synchronous = NORMAL`; DDL idempotente; `PRAGMA user_version = 1` (`SCHEMA_VERSION`).
- `open_in_memory()`: mesmos PRAGMAs e esquema, **sem** `journal_mode=WAL` (não existe para
  `:memory:` — documentado no rustdoc e no README).
- Tabela: `CREATE TABLE IF NOT EXISTS fsm_events (run TEXT NOT NULL, seq INTEGER NOT NULL,
  event TEXT NOT NULL, PRIMARY KEY (run, seq)) WITHOUT ROWID`.
- `append`: serializa o evento para JSON e faz tudo numa transação `BEGIN IMMEDIATE` —
  `seq = COALESCE(MAX(seq), 0) + 1` do `run` e `INSERT`; devolve o `seq`. O lock de escrita é
  adquirido no `BEGIN`, então duas conexões/processos no mesmo run não podem calcular o mesmo
  `seq` nem deixar buraco.
- `load`: `SELECT seq, event ... WHERE run = ?1 ORDER BY seq`; run desconhecido → `Vec` vazio.
- Extras: `list_runs() -> Result<Vec<String>, StoreError>` (DISTINCT, ordenado) e
  `event_count(run) -> Result<u64, StoreError>`.
- Erros: todo `rusqlite::Error` → `StoreError::Backend(String)` com o texto original (e contexto
  em `open`); `serde_json::Error` → `StoreError::Codec` tanto na escrita quanto na leitura de
  JSON inválido gravado no banco. `seq`/contagem negativos (impossíveis pelo esquema) também viram
  `Backend`, nunca `unwrap`.
- `SqliteEventStore` deriva `Debug` (satisfaz `missing_debug_implementations`), é `Send` e não
  `Sync` (uma conexão por instância; `append` recebe `&mut self`, como o trait exige).

### Testes (14 no total, todos verdes)

- Unitários (`src/lib.rs`): PRAGMAs de arquivo (`journal_mode=wal`, `synchronous=1`/NORMAL,
  `busy_timeout=5000`, `user_version=1`), esquema/PRAGMAs em memória + texto do DDL com
  `WITHOUT ROWID` e `PRIMARY KEY (run, seq)`, numeração 1..n + ordem do `load`, run desconhecido.
- `tests/event_store.rs`: persiste após fechar/reabrir (inclusive continua em 3); isolamento entre
  runs (cada run começa em 1); **concorrência** 4 threads × 50 appends, cada thread com sua própria
  conexão ao mesmo arquivo → 200 `seq` devolvidos únicos e iguais a `1..=200`, log ordenado sem
  buraco, `event_count = 200`; JSON corrompido inserido por fora → `StoreError::Codec` (sem panic);
  criação de diretórios pai.
- `tests/fsm_run.rs`: abre `Run`, aplica `Started`+`Ticked`, dropa o `Run` (crash simulado), reabre
  do arquivo e verifica estado (`Working(1)`), `last_seq` e **efeitos pendentes idênticos** (mesmos
  valores e mesmos `Pending::id`, conferidos contra `kit_fsm::effect_id`); transição inválida é
  rejeitada e **não** é gravada (log vazio depois); dois runs no mesmo arquivo não se misturam;
  log corrompido faz `Run::open` devolver `FsmError::Store(StoreError::Codec)` sem panic.

## 2. Comandos executados e saída resumida

```bash
export CARGO_TARGET_DIR=target-fsm-sqlite

cargo test -p kit-fsm-sqlite
# unittests src/lib.rs .......... 4 passed
# tests/event_store.rs ......... 5 passed
# tests/fsm_run.rs ............. 4 passed
# Doc-tests .................... 1 passed
# (14 testes, 0 failed)

cargo clippy -p kit-fsm-sqlite --all-targets -- -D warnings
# Finished `dev` profile [unoptimized + debuginfo] target(s) — sem warnings

cargo fmt -p kit-fsm-sqlite && cargo fmt -p kit-fsm-sqlite --check
# FMT OK

bash scripts/check-kit-independence.sh
# OK: nenhum kit-* depende de chieko-*.

# repetição do teste de concorrência para checar flakiness:
for i in $(seq 1 15); do cargo test -p kit-fsm-sqlite --test event_store concurrent -- --exact; done
# 15/15 "test result: ok" (nenhuma falha de SQLITE_BUSY nem seq repetido)
```

`cargo metadata` confirma `kit-fsm-sqlite` como membro do workspace (glob `crates/kit/*`, raiz
intocada), `edition 2024`, `rusqlite ^0.43` com feature `bundled`.

## 3. O que NÃO foi feito / não verificado

- **Não** rodei `cargo test --workspace` nem `cargo clippy --workspace` (proibido neste contexto de
  agentes paralelos). Só o gate do crate + o script de independência.
- **Não** testei concorrência entre **processos** distintos: o teste usa 4 threads com 4 conexões
  independentes ao mesmo arquivo. O comportamento cross-process depende do mesmo lock de escrita do
  SQLite (`BEGIN IMMEDIATE` + `busy_timeout`), mas isso não foi exercitado com binários separados.
- **Não** testei cenários de falha do sistema de arquivos (disco cheio, banco somente-leitura,
  WAL bloqueado por outro processo morto), nem `SQLITE_BUSY` esgotando o `busy_timeout`.
- **Não** medi performance (throughput de `append`, tamanho do WAL, checkpoint).
- **Não** integrei o crate a nenhum consumidor real (`chieko-research` ainda não tem executor; nada
  usa `EventStore` persistente hoje).
- **Não** criei ADR nem atualizei `MEMORY.md` / `crates/README.md` / `Cargo.toml` da raiz — fora do
  escopo permitido. Ou seja: `kit-fsm-sqlite` ainda **não** está listado na tabela de crates do
  `crates/README.md`.
- **Não** verifiquei MSRV do crate isoladamente (toolchain local: `rustc 1.100.1`).
- `Cargo.lock` (não rastreado no git) foi atualizado automaticamente pelo cargo ao compilar; não é
  uma edição manual e não deve ser commitado por esta tarefa. Consequência: se outro agente apagar
  ou reescrever `Cargo.lock`, o primeiro build pode exigir `cargo update -p kit-fsm-sqlite` — nada
  além disso muda no workspace.

## 4. Decisões tomadas

1. **Dependências via `[workspace.dependencies]`** (`kit-fsm.workspace = true`,
   `rusqlite.workspace = true`, `serde_json.workspace = true`, dev: `serde`, `tempfile`). Nenhuma
   entrada nova no workspace foi necessária; `rusqlite` já traz `bundled` e a versão `0.43` usada
   por `crates/store`, o que garante a "mesma versão" pedida sem duplicar requisito de versão em
   outro lugar. `serde` entrou só como dev-dependency (o teste de integração precisa de
   `Serialize`/`Deserialize` na `Machine` de exemplo); o crate em si não usa `serde` diretamente.
2. **`#[derive(Debug)]` no store** em vez de `impl Debug` manual — `rusqlite::Connection` já é
   `Debug` e o lint `missing_debug_implementations` fica satisfeito.
3. **WAL só em arquivo**: `pragma_update_and_check(..., "WAL", ...)` falharia/mentiria em
   `:memory:`; `open_in_memory` chama o mesmo `finish()` (PRAGMAs + DDL + `user_version`) sem o
   `journal_mode`. Documentado como divergência consciente.
4. **`user_version = 1` gravado só quando `current < 1`** (mesmo padrão de
   `chieko-store::schema::migrate`), para não reescrever a página em toda abertura. Não há
   mecanismo de migração futura ainda (`SCHEMA_VERSION` é uma constante pública para permitir
   isso depois).
5. **`StoreError::Codec` para JSON inválido na leitura** (e não `Backend`): é corrupção de
   conteúdo, não falha do driver, e o consumidor precisa distinguir os dois casos. No `Run::open`
   isso aparece como `FsmError::Store(StoreError::Codec(..))`.
6. **`event_count` devolve `u64`** (coerente com `Seq = u64`), reaproveitando o mesmo conversor
   `i64 → u64` que trata valores negativos como `Backend` (sem `unwrap`).
7. **`WITHOUT ROWID`** conforme especificado: a PK `(run, seq)` é a própria ordem de leitura, então
   não há índice extra.
8. **Sem `foreign_keys`**: o esquema tem uma única tabela e nenhuma FK; o PRAGMA de
   `chieko-store` não foi copiado por não ter efeito aqui.
9. **Teste de corrupção usa `rusqlite` direto** (segunda conexão) em vez de expor um método de
   escrita cru no store público: mantém a API mínima e testa exatamente o que o `load` vê.

## 5. Pendências / próximo passo sugerido

- Escrever o **executor** que usa o log (portas Search/Fetch/Llm/Persist) e então trocar
  `MemoryStore` por `SqliteEventStore` em `chieko-research` — só aí o crate passa a ter consumidor
  real (e o caminho de `spawn_blocking` precisa ser desenhado).
- (Dono do workspace) incluir `kit-fsm-sqlite` na tabela de `crates/README.md` e registrar a
  decisão de backend de log; eventualmente uma tabela `fsm_effects` para deduplicar efeitos por
  `Pending::id` (`UNIQUE(effect_id)`), que é o uso pretendido de `kit_fsm::effect_id`.
- Se aparecer cenário multi-processo real, adicionar teste com dois processos (`std::process`)
  ou `tempfile` + `Command` e considerar retry explícito em `SQLITE_BUSY`.
