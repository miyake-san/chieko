# kit-fsm-sqlite

Backend **SQLite** para o log de eventos do [`kit-fsm`](../fsm). Implementa
`kit_fsm::EventStore` guardando cada evento como JSON numa tabela append-only (`fsm_events`),
numerada por execução (`run`, `seq`). O estado da máquina nunca é gravado: é sempre derivado do
log por replay (`kit_fsm::Run`).

```rust
use kit_fsm::{EventStore, Run};
use kit_fsm_sqlite::SqliteEventStore;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
// Log de uma execução: quem abre a conexão é o chamador.
let mut store = SqliteEventStore::open("fsm-events.db")?;
store.append("run-1", &serde_json::json!({"type": "Started"}))?;

// `Run` reaplica o log ao abrir (inclusive depois de um crash).
let run = Run::<MinhaMaquina, _>::open("run-1", store)?;
assert_eq!(run.last_seq(), 1);
# Ok(())
# }
```

## Garantias

- **WAL** + `busy_timeout` = 5000 ms + `synchronous=NORMAL` (mesma configuração de
  `chieko-store`); `PRAGMA user_version = 1`.
- `append` roda em `BEGIN IMMEDIATE`: `seq = max(seq) + 1` do run (1 no primeiro evento) e o
  `INSERT` são atômicos. Várias conexões/processos no mesmo arquivo nunca repetem nem pulam `seq`.
- `load` devolve `(seq, evento)` em ordem; run desconhecido → `Vec` vazio.
- Erros do `rusqlite` viram `StoreError::Backend(String)`; JSON inválido no banco vira
  `StoreError::Codec` (o `Run::open` falha, sem panic).
- Extras de introspecção: `list_runs()` e `event_count(run)`.

## Notas

- Uma conexão por instância; `SqliteEventStore` é `Send`, não `Sync`. O SQLite é síncrono:
  em servidores `async`, use dentro de `spawn_blocking`.
- `open_in_memory()` não usa WAL (não existe para `:memory:`); serve para testes.
- Camada `kit-*`: nenhuma dependência de `chieko-*` (checado por
  `scripts/check-kit-independence.sh`).
