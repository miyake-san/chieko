# Durable execution para o núcleo de pesquisa: Restate e alternativas

> **Data:** 2026-12-09 · **Contexto:** núcleo event-sourced descrito em
> [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md) §3. É um redutor puro
> `(Estado, Evento) → (Estado, Vec<Efeito>)`; LLM, busca, fetch e classificador são efeitos gravados num log SQLite.
> **Pergunta:** vale usar um runtime de durable execution, como o Restate, em vez de (ou junto com) o log próprio?
> **Marcas:** sem marca = fato com fonte · 💭 = inferência/recomendação.

## 1. Resposta curta

- **O Restate encaixa no modelo.** Cada efeito do redutor vira um `ctx.run(...)`, que grava o resultado no journal
  e o devolve no replay. O redutor puro já cumpre de graça a exigência de determinismo do Restate.
- **Mas não deve ser o runtime padrão do Chieko.** 💭 Três motivos:
  1. Ele **exige um servidor separado**, que chama o seu código por HTTP. Não há modo embutido.
  2. O servidor **reserva de 1,5 a 4,75 GiB de memória** por padrão. Isso fere o local-first: CLI e MCP stdio.
  3. O journal é **log de execução retido por 24 h**, não event store. O Chieko continuaria precisando do próprio
     log, e haveria **dois logs de verdade**.
- 💭 **Recomendação:**
  - **Log SQLite próprio como fonte de verdade.**
  - Uma porta mínima de execução de efeitos (`EffectRuntime`).
  - No cluster, Postgres com leases.
  - Um **adaptador Restate opcional**, só se surgir necessidade real de HA com quórum ou de orquestração entre
    vários serviços.

## 2. Restate em detalhe

### 2.1 Servidor

- **Versão e empacotamento:** binário único em Rust. A última estável é a **v1.8.1** (2026-10-21); a v1.8.2-rc.2
  saiu em 2026-12-08 ([releases](https://github.com/restatedev/restate/releases)).
- **Num nó único, um só processo faz tudo:** ingress, log, processamento e metadados
  ([architecture](https://docs.restate.dev/references/architecture)).
- **Bifrost:** log durável, segmentado e reconfigurável. A escrita é confirmada por quórum.
- **Partition processors com RocksDB:** o estado *"can always be rebuilt from the log and is not a second source of
  truth"*. O RocksDB guarda journal, idempotência, estado dos virtual objects e timers.
- **Metadados e snapshots:** metadata store em Raft, snapshots no S3.
- **Primitivas** ([restate-sdk docs](https://docs.rs/restate-sdk/latest/restate_sdk/)):
  - services;
  - **virtual objects**, com um handler ativo por chave;
  - **workflows**: o `run` executa *"exactly once per workflow instance"*;
  - awakeables, durable promises, timers e estado K/V.
- **Idempotência e retenção:** `Idempotency-Key` com resposta guardada por 24 h. Journal, idempotência e workflow
  também ficam **retidos por 24 h por padrão**
  ([configuration](https://docs.restate.dev/services/configuration.md)).
- **Retry padrão:** exponencial, a partir de 50 ms, até 70 tentativas, depois `pause`.
- **Observabilidade:** UI em `:9070`, introspecção por SQL (`sys_invocation`, `sys_journal`, `state`…) e
  OpenTelemetry ([sql-introspection](https://docs.restate.dev/references/sql-introspection.md)).
- **Telemetria de uso:** envia versão e uptime via Scarf. Desligue com `DO_NOT_TRACK=1`
  ([installation](https://docs.restate.dev/installation.md)).

### 2.2 SDK Rust

- `restate-sdk` **0.13.0** (2026-10-28), **MIT**. O README avisa: *"in active development, and might break across
  releases"* ([sdk-rust](https://github.com/restatedev/sdk-rust)).
- Macros `#[restate_sdk::service]`, `#[object]` e `#[workflow]`. O serviço é exposto via
  `HttpServer::new(Endpoint::builder()…)`.
- **Gravação do não determinístico**
  ([ContextSideEffects](https://docs.rs/restate-sdk/latest/restate_sdk/context/trait.ContextSideEffects.html)):
  - `ctx.run(...)` grava o resultado e, nos retries, faz replay em vez de reexecutar;
  - o tipo precisa ser `Serialize + Deserialize`, e não se pode usar `ctx` dentro do closure;
  - é preciso fazer `await` imediato;
  - `RunRetryPolicy` controla os retries;
  - `rand_uuid` e `random_seed` são estáveis entre retries.
- **Semântica:** se o processo cai *durante* um `ctx.run`, a operação é refeita. *"Its result is discarded, but its
  side effects still happen"* ([durable-steps](https://docs.restate.dev/develop/ts/durable-steps.md)). Ou seja,
  at-least-once até o resultado entrar no journal.
- **IA** ([docs.restate.dev/ai](https://docs.restate.dev/ai)):
  - integrações com Vercel AI SDK, OpenAI Agents SDK, Google ADK, Pydantic AI e LangChain;
  - o padrão é *"Every LLM response is persisted. On recovery, the result is replayed from the journal"*;
  - **sem streaming dentro de `ctx.run`**;
  - recomenda limitar retries por causa do custo do LLM;
  - **não há exemplo de IA em Rust**, só TS e Python ([ai-examples](https://github.com/restatedev/ai-examples)).

### 2.3 Licença

- **Servidor: BSL 1.1**, que vira Apache 2.0 **4 anos após cada release**
  ([LICENSE](https://raw.githubusercontent.com/restatedev/restate/main/LICENSE)).
  - O *Additional Use Grant* proíbe só oferecer um *"Public Restate Platform Service"*, isto é, terceiros
    registrando os próprios services nas APIs do Restate que você hospeda.
  - Produção própria é permitida, e um SaaS com camada de abstração própria também.
- **SDKs:** MIT.
- 💭 O uso do Chieko, local ou SaaS com MCP e GUI próprios, cabe nas permissões.

### 2.4 Deploy e recursos

- **Local:** brew, npm, binário ou Docker; `restate up` sobe um dev server.
- **Kubernetes** ([deploy/kubernetes](https://docs.restate.dev/server/deploy/kubernetes.md)):
  - **Restate Operator**, com os CRDs `RestateCluster`, `RestateDeployment` e `RestateCloudEnvironment`;
  - ou o Helm chart `oci://ghcr.io/restatedev/restate-helm`, que por padrão sobe um StatefulSet de uma réplica e
    pede **4 Gi**.
- **Memória padrão** ([server/memory](https://docs.restate.dev/server/memory.md)): RocksDB 2 GiB, query engine
  1 GiB, cache do Bifrost 250 MiB e invoker 1,5 GiB. Para dev, cerca de 1,5 GiB.

## 3. Comparativo

| | Restate | Temporal | Duroxide | DBOS | Golem | Inngest | **ES próprio (SQLite → Postgres)** |
|---|---|---|---|---|---|---|---|
| Modelo | replay do handler + journal de `ctx.run` | replay do código a partir do histórico | replay da orquestração, no estilo DTF | replay com steps gravados | oplog na fronteira WASM–host | — | **fold dos eventos; efeitos nunca são reexecutados no replay** 💭 |
| Restrições de código | ordem dos calls de `ctx` determinística | *"same commands in the same order"* | sem `tokio::select!`, `std::time` ou `rand` | corpo determinístico | nenhuma, dentro da mesma versão | — | só o redutor é puro, que já é a premissa |
| Rust | SDK 0.13, pode quebrar | **SDK GA em 04/09/2026** (`temporalio-sdk` 1.4.0) | nativo 0.2.1, *preview* | 0.6.0, pré-produção, **só Postgres** | 1ª classe | **sem SDK Rust** | nativo |
| Embutível? | não (servidor) | não (servidor) | **sim** (Tokio + SQLite/PG) | biblioteca, mas exige PG | não (nó único exige S3) | não | **sim** |
| Licença | BSL 1.1 (servidor) / MIT (SDK) | MIT | MIT | MIT | BSL 1.1 | servidor SSPL | sua |
| Local-first | fraco 💭 | fraco 💭 | bom | fraco | fraco | fraco | **ótimo** |
| Kubernetes | **ótimo** (operator) | bom | médio 💭 | bom (PG) | médio | bom (Helm + KEDA) | médio: StatefulSet → PG 💭 |
| Custo operacional | médio (mais um stateful) | alto 💭 | baixo | médio | médio/alto | médio | baixo (mas o código é seu) |

Fontes da tabela: [Temporal Rust GA](https://temporal.io/blog/build-durable-applications-rust-temporal-rust-sdk-now-generally-available), [Duroxide](https://github.com/microsoft/duroxide), [DBOS Rust](https://docs.rs/dbos/latest/dbos/), [Golem durable execution](https://learn.golem.cloud/v1.6/concepts/durable-execution), [Golem deploy modes](https://learn.golem.cloud/v1.6/deploy/modes), [Inngest](https://raw.githubusercontent.com/inngest/inngest/main/README.md), [Inngest self-hosting](https://www.inngest.com/docs/self-hosting.md).

**Observações:**
- **Duroxide** faz replay de *código de orquestração*. 💭 No Chieko isso duplicaria o papel do redutor, que já é a
  orquestração determinística. Serve como referência de design do provider SQLite, não como dependência.
- **Temporal** ficou viável em Rust desde setembro. 💭 Mas é o mais pesado de operar, e o modelo de replay de código
  também duplicaria o redutor.
- **Golem** reenvia requisições em voo com `idempotency-key` automático. *"Golem's control ends at the network
  boundary."*

## 4. Desenho recomendado 💭

### 4.1 O log continua sendo o núcleo

```text
           ┌──────────── chieko-core (puro) ────────────┐
 eventos ─▶│ reduce(state, event) → (state', effects)   │─▶ efeitos com effect_id determinístico
           └─────────────────────────────────────────────┘
                     ▲                                │
                     │ append idempotente             ▼
           ┌─────────┴────────── EventStore ───────────────┐      ┌──── EffectRuntime ─────┐
           │ SQLite (local) │ Postgres (cluster)            │◀────▶│ Local (tokio)          │
           │ UNIQUE(effect_id), seq monotônica por run      │      │ Postgres SKIP LOCKED   │
           └────────────────────────────────────────────────┘      │ Restate (opcional)    │
                                                                    └───────────────────────┘
```

```rust
/// A fonte da verdade. Nunca depende do runtime.
pub trait EventStore {
    fn append(&self, run: RunId, ev: &Event) -> Result<Seq>;               // idempotente por effect_id
    fn load(&self, run: RunId, upto: Option<Seq>) -> Result<Vec<(Seq, Event)>>;
}

/// Onde e como os efeitos executam. Trocável sem tocar no núcleo.
pub trait EffectRuntime {
    async fn claim_pending(&self, worker: WorkerId, lease: Duration) -> Result<Vec<PendingEffect>>;
    async fn complete(&self, effect_id: EffectId, outcome: EffectOutcome) -> Result<()>;
    async fn schedule_timer(&self, run: RunId, at: DateTime<Utc>, ev: Event) -> Result<()>;
}
```

### 4.2 Idempotência de efeitos (todas as opções)

- O `effect_id` é derivado de `hash(run_id, seq_do_evento_causador, índice)`.
- O log grava `EffectStarted{effect_id}` antes e `EffectCompleted{effect_id, result}` depois, com
  `UNIQUE(effect_id)`.
- Na retomada, só se refazem os `Started` sem `Completed` (at-least-once).
- O `effect_id` vai como *idempotency key* ao provedor, quando ele aceita, e como chave de cache.
- **Vale para qualquer runtime:** uma chamada a LLM interrompida antes de gravar **é paga de novo e pode devolver
  outro texto**. Nenhum runtime evita isso. Eles só garantem que, *depois de gravado*, o replay usa o mesmo resultado.

### 4.3 Quando ligar o adaptador Restate

| Sinal | Ação |
|---|---|
| Uso local e um usuário | SQLite + `LocalRuntime` (tokio). Sem Restate |
| Cluster com poucos workers | Postgres + `PgRuntime` (`SELECT … FOR UPDATE SKIP LOCKED`, leases). Sem Restate |
| HA com quórum, muitos nós, orquestração entre serviços heterogêneos, timers de longa duração em escala | `RestateRuntime`: cada efeito vira `ctx.run`, um `#[workflow]` por `run_id`, e o resultado é **também** gravado no `EventStore` de forma idempotente |

**Riscos do adaptador:**
- **Dois logs:** o journal de 24 h e o event store podem divergir. Mitigação: append idempotente por `effect_id`,
  e o histórico de domínio nunca é lido do Restate.
- **Streaming:** não sai de dentro de `ctx.run`; os tokens vão para a UI por outro canal.
- **SDK 0.x:** fixe a versão e respeite a tabela de compatibilidade servidor×SDK.
- **Lock-in:** fica confinado ao adaptador, porque o redutor não conhece `ctx`.

## 5. Próximos passos

1. ADR "núcleo event-sourced + `EffectRuntime`" (ver a recomendação 1 do documento da FSM).
2. Implementar `SqliteEventStore` + `LocalRuntime` com testes de crash e retomada: matar no meio de um efeito e
   conferir que retoma só o pendente.
3. Teste de propriedade: `fold(load(run)) == estado ao vivo` para sequências aleatórias de eventos.
4. Adiar `PgRuntime` e `RestateRuntime` até haver o modo cluster (ver
   [`arquitetura-componentizada-k8s-kcl.md`](arquitetura-componentizada-k8s-kcl.md)).
