# Arquitetura componentizada "Kubernetes alike" com KCL

> **Data:** 2026-12-09
> **Objetivo:** o Chieko inteiro componentizável, declarativo no estilo Kubernetes, configurável em KCL. Deve rodar
> **local (binário único)** e **em cluster** com os *mesmos* recursos.
> **Relacionados:**
> - [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md) (núcleo FSM)
> - [`durable-execution-restate.md`](durable-execution-restate.md) (log e runtime)
> - [`memoria-exportavel-okf.md`](memoria-exportavel-okf.md) (hook de memória)
> - [`../rust-migration/handoff-10-migration-plan.md`](../rust-migration/handoff-10-migration-plan.md) (crates)
>
> **Marcas:** sem marca = fato com fonte · 💭 = inferência/recomendação.

## 1. Resposta curta 💭

- **Adote o *modelo* do Kubernetes, não a *infraestrutura* dele.** Construir um API server com admission, RBAC,
  conversão de versões e watch remoto para um app local-first é overengineering. Adotar o envelope e o loop de
  reconciliação é barato e casa bem com o redutor determinístico:
  - `apiVersion/kind/metadata/spec/status` + `conditions`;
  - reconciliação *level-triggered*.
- **O precedente direto é o Dapr.** Os componentes dele são CRDs, e *"the same definitions work outside
  Kubernetes"*: em modo self-hosted o sidecar lê os mesmos YAMLs do disco
  ([component schema](https://docs.dapr.io/reference/resource-specs/component-schema/)).
- **O KCL entra como linguagem opcional de autoria e validação dos recursos.** O Rust continua sendo a validação
  definitiva, e YAML/JSON puros são sempre aceitos.
- **Componentização em três níveis:**
  1. traits + features do Cargo, para o código próprio;
  2. **componentes WASM**, para plugins sandboxados (classificador, exportador de memória, engines de terceiros);
  3. processos MCP/gRPC, para fronteiras com agentes externos e workers de cluster.

## 2. O modelo "Kubernetes alike"

### 2.1 O que copiar das convenções do K8s

([API conventions](https://github.com/kubernetes/community/blob/master/contributors/devel/sig-architecture/api-conventions.md),
[controllers](https://kubernetes.io/docs/concepts/architecture/controller/))

- **`spec`** é o estado desejado. **`status`** traz *"the most recent observations of actual state"*.
- **Conditions** têm `type`, `status` (True/False/Unknown), `reason` (obrigatório), `message`,
  `lastTransitionTime` e **`observedGeneration`**.
- O sistema é ***level-based, not edge-based***. O controller converge para o `spec` mais recente e pode pular
  estados intermediários.
- As convenções preferem *"simple controllers rather than one monolithic set of control loops"*.

### 2.2 Precedentes fora do Kubernetes

| Projeto | O que mostra | Serve ao Chieko? |
|---|---|---|
| **Dapr** | `kind: Component` idêntico dentro e fora do K8s; *pluggable components* via gRPC em Unix socket ([docs](https://docs.dapr.io/developing-applications/develop-components/pluggable-components/pluggable-components-overview/)) | **Modelo a seguir** |
| Backstage catalog | Envelope KRM só como modelo de dados, sem controller ([descriptor](https://backstage.io/docs/features/software-catalog/descriptor-format/)) | Para o envelope |
| kcp / generic-controlplane | Control plane estilo K8s sem pods, em Go, *"not yet ready for production"* ([repo](https://github.com/kcp-dev/generic-controlplane)) | Não |
| Crossplane, Kratix | Exigem um cluster K8s | Só no modo cluster |
| kine (k3s) | API do etcd sobre SQLite, só um subconjunto ([repo](https://github.com/k3s-io/kine)) | Não (pesado demais para local) |
| Acorn | Arquivado em 03/2024 ([FOSS Force](https://fossforce.com/2024/03/why-acorn-labs-turned-on-a-dime-and-shifted-from-kubernetes-to-ai)) | Alerta contra camadas "developer-friendly" sobre o K8s |

### 2.3 kube-rs: o que dá para usar sem cluster

[`kube` 5.3.0](https://docs.rs/kube/latest/kube/) é CNCF Sandbox.

- **`#[derive(CustomResource)]`**, `crd()` e o schema OpenAPI via `schemars` **funcionam sem cluster**. Só o
  `Api<K>` precisa de um ([derive](https://docs.rs/kube/latest/kube/derive.CustomResource.html)). Também há
  validação CEL local com `#[kube(cel)]`.
- **`Controller::new` exige um `Api`.** A variante `Controller::for_stream` aceita qualquer `Stream`, mas fica atrás
  da feature **`unstable-runtime-stream-control`**
  ([Controller](https://docs.rs/kube/latest/kube/runtime/struct.Controller.html)).
- Crates de reconciler genérico (`nocontrol` 0.0.5, `optative`) são imaturos.
- 💭 **Decisão:**
  - um trait `Reconciler` próprio (cerca de 300 a 600 linhas: workqueue, dedup por chave, requeue com backoff);
  - um adaptador para `kube::runtime::Controller`, só atrás da feature `k8s`;
  - os tipos usam `CustomResource` com essa mesma feature, para gerar CRDs sem pagar o custo no binário local.

## 3. Recursos do Chieko 💭

Grupo `chieko.dev/v1alpha1`. Tipos em Rust (`chieko-api`, `serde` + `schemars`) são a fonte da verdade.

| Kind | Classe | Papel | Status / conditions |
|---|---|---|---|
| `KnowledgeVault` | config | Raiz Markdown + índice FTS5 | `Indexed`, `SchemaCompatible` |
| `LlmProvider` | config | Endpoint, modelo e **`secretRef`**. A chave nunca fica inline: vai no keychain local ou num Secret K8s | `Reachable` |
| `SearchEngine` | config | `impl: builtin:<nome>` \| `wasm:oci://…@sha256` \| `mcp:<server>`; rate limit; `egress` (allowlist) | `Ready` |
| `Classifier` | config/plugin | Reranker, injection ou NLI: `impl` nativo (`ort`) ou WASM; hash do modelo | `Loaded` |
| `ResearchPolicy` | política | Budgets (iterações, fontes, tokens, custo), domínios, limites de plugin (fuel, memória, timeout) | — |
| `ResearchPipeline` | template | Estados habilitados, engines, classificadores, modo (`tool` \| `byok`) | — |
| `MemoryExport` | config | Exportadores (`okf`, `skill`, `brief`), destino, hooks externos | `lastExportedSeq` |
| `ResearchJob` | execução | Pergunta + refs (pipeline, policy, providers). **`spec` imutável após o início**, como um `Job` | ver §3.1 |

### 3.1 Como o `status` reflete a FSM

- **`status.phase` é uma *projeção* do `fold` do event log**, nunca um estado independente. Isso evita duas
  máquinas de estado. Valores: `Pending | Planning | Searching | Ranking | Fetching | Screening | Assessing |
  Synthesizing | Verifying | Succeeded | Failed`.
- **Conditions ortogonais:**
  - `WaitingForLlm`: no modo tool, o harness ainda não respondeu `research_submit`;
  - `BudgetExceeded`, `ProviderDegraded`, `MemoryExported`, `Ready`.
- `status.eventSeq` (último evento), `status.iteration` e `status.pendingEffects[]` (com `effect_id`).
- **O reconcile de `ResearchJob`:**
  1. lê `spec` e o log;
  2. faz `fold(reduce)`, que é determinístico;
  3. despacha só os efeitos sem `EffectCompleted`;
  4. escreve o `status`.
  
  Ele é **um driver fino do redutor**, não uma segunda lógica.

## 4. KCL

### 4.1 Situação

- Linguagem de configuração e política baseada em restrições, escrita em Rust e C
  ([repo](https://github.com/kcl-lang/kcl)).
- **CNCF Sandbox** desde 20/09/2023. **v0.13.4 (08/12/2026)**, cerca de 2,5k estrelas
  ([releases](https://github.com/kcl-lang/kcl/releases)).
- Recursos úteis:
  - schemas tipados com defaults e blocos **`check:`**
    ([schema](https://www.kcl-lang.io/docs/user_docs/guides/schema-definition));
  - `kcl vet` valida JSON/YAML contra um schema;
  - **`kcl import -m crd|jsonschema|openapi|…`** ([import](https://www.kcl-lang.io/docs/tools/cli/kcl/import));
  - módulos em **registry OCI** (`kcl mod push/pull`);
  - plugins para kubectl, Helm e Kustomize, **Crossplane `function-kcl`** e **ArgoCD CMP**
    ([gitops](https://kcl-lang.io/docs/user_docs/guides/gitops/gitops-quick-start)).
- `kcl export --target=rust` surgiu na **v0.13.3**. É novo demais para ser a fonte da verdade.

### 4.2 Embutir no binário Rust: atenção

([Rust API](https://www.kcl-lang.io/docs/reference/xlang-api/rust-api))

- **Não está no crates.io.** A doc manda `cargo add kcl-lang --git https://github.com/kcl-lang/kcl`.
- No crates.io, **`kcl-lib` e `kcl-api` são de outro projeto** (KittyCAD). 💭 **Fixe a dependência por
  `git` + `tag`** para não puxar o crate errado.
- **API:** `exec_program` (devolve YAML), `validate_code{code, data}`, `format_*`, `lint_path`, `test`,
  `update_dependencies`.
- **Sem LLVM agora:** o caminho de execução é o `kcl-evaluator`, um interpretador.
- **Pesos e incertezas:**
  - `kcl-api` puxa **`tokio` com `full`**, `prost` e `protoc` vendored;
  - a MSRV é inconsistente (1.83, 1.84 e 1.91 na v0.13.0);
  - o tamanho do binário não é publicado: medir.
- 💭 **Mitigação:** feature `kcl` opcional. Sem ela, o Chieko pode **invocar o binário `kcl` como subprocesso**, e
  YAML/JSON continuam aceitos.

### 4.3 Fluxo de schemas 💭

```text
tipos Rust (chieko-api, serde+schemars, CustomResource[k8s])
   │  teste de CI
   ├─▶ JSON Schema por kind ──┐
   └─▶ CRD YAML (Foo::crd()) ─┴─▶ kcl import -m crd ─▶ módulo KCL `chieko` (gerado, nunca editado)
                                                          │
                                módulo `chieko-policy` (escrito à mão: check: de budgets, domínios)
                                                          │
                                     publicados em oci://ghcr.io/<org>/chieko-kcl
```

### 4.4 Exemplo: o que o usuário escreve 💭

```kcl
import chieko.v1alpha1 as c

_policy = c.ResearchPolicy {
    metadata = {name = "default"}
    spec = {
        budget = {maxIterations = 4, maxSources = 40, maxLlmTokens = 400000}
        allowedDomains = ["*.sqlite.org", "docs.rs", "github.com"]
        plugins = {fuel = 50_000_000, memoryMiB = 256, timeoutMs = 5000}
    }
    check:
        spec.budget.maxIterations <= 10, "pesquisas com mais de 10 iterações exigem revisão"
}

_pipeline = c.ResearchPipeline {
    metadata = {name = "evidence-first"}
    spec = {
        mode = "tool"   # o harness executa a LLM (research_next/research_submit)
        engines = ["searxng", "arxiv"]
        classifiers = {rerank = "bge-reranker-v2-m3", injection = "prompt-guard-2-22m"}
    }
}

job = c.ResearchJob {
    metadata = {name = "fts5-ranking", labels = {project = "chieko"}}
    spec = {
        question = "Como ranquear resultados do FTS5 por relevância a partir de Rust?"
        pipelineRef = _pipeline.metadata.name
        policyRef = _policy.metadata.name
        memoryExportRef = "okf-default"
    }
}
```

**Modo local:**
1. `chieko apply -f job.k` roda o `exec_program` embutido e obtém YAML.
2. `serde` desserializa e **o Rust revalida** os dados.
3. Upsert no store SQLite com `generation++`.
4. O reconciler acorda.

**Modo cluster:** `kcl run job.k | kubectl apply -f -`, ou ArgoCD com o CMP do KCL. Um segundo módulo,
`chieko-deploy`, gera Deployment, StatefulSet e CRDs do próprio Chieko, ou os values de um Helm chart.

## 5. Componentização

### 5.1 Três mecanismos 💭

| Mecanismo | Use para | Custo |
|---|---|---|
| **Trait + feature do Cargo** | Código próprio, quente e versionado junto: core, store, KB, providers LLM, engines oficiais | Recompilar para adicionar; sem isolamento |
| **Componente WASM** (Component Model, WIT) | Plugins sandboxados e de terceiros, carregados em runtime e distribuídos por OCI: **classificador**, **exportador de memória**, engines de terceiros | Manter WIT versionado; wasmtime aumenta o binário; churn do WASI 0.3 |
| **Processo MCP / gRPC** | Fronteira com agentes externos (os 5 servidores MCP), modelos pesados em Python, workers de cluster | IPC, ciclo de vida de processos |

### 5.2 Estado do WebAssembly Component Model

- **WASI 0.3.0 saiu em 11/06/2026**, com async nativo (`stream<T>`, `future<T>`). A 0.3.1 saiu em 11/08/2026.
  **Não há data para a 1.0** ([WASI P3](https://wasi.dev/releases/wasi-p3), [roadmap](https://wasi.dev/roadmap)).
- A wasmtime está na 51.x. As APIs async do componente ficam atrás de `component-model-async`
  ([docs](https://docs.rs/wasmtime/latest/wasmtime/component/index.html)).
- O `cargo-component` está sendo **depreciado**. O caminho atual é `cargo build --target wasm32-wasip2` +
  `wit-bindgen` ([guia](https://component-model.bytecodealliance.org/language-support/building-a-simple-component/rust.html)).
- **Modelo a copiar: Zed.** As extensões são Rust compilado para `wasm32-wasip2`, e os **WIT são versionados por
  diretório** (`wit/since_v0.2.0`): o host escolhe a versão que a extensão usou
  ([Zed extensions](https://zed.dev/blog/zed-decoded-extensions)).
- Alternativas: Extism (módulos core, contrato menos tipado), wasmCloud (CNCF Incubating) e Spin (CNCF Sandbox).

### 5.3 Interfaces WIT propostas 💭

Começar pelos plugins **sem I/O**:

```wit
package chieko:plugins@0.1.0;

interface classifier {
  record scored { index: u32, score: f32 }
  classify: func(kind: string, query: string, inputs: list<string>) -> result<list<scored>, string>;
}

interface memory-exporter {
  record rendered-file { rel-path: string, bytes: list<u8> }
  /// projection = JSON canônico (JCS) da SessionProjection; função pura
  render: func(projection: string) -> result<list<rendered-file>, string>;
}

world classifier-plugin { export classifier; }
world exporter-plugin   { export memory-exporter; }
```

- Engines de busca de terceiros vêm depois, com `wasi:http` e a allowlist do `SearchEngine.spec.egress` aplicada
  **pelo host**.
- Os limites de *fuel*, memória e timeout vêm do `ResearchPolicy`.
- 💭 O resultado de um plugin é um **efeito gravado** (`Classified`, `MemoryExported`). Assim, trocar ou atualizar
  um plugin nunca altera o replay de um run antigo.

## 6. Arquitetura integrada 💭

```text
                ┌──────────────── superfícies (clientes do ResourceStore) ────────────────┐
                │ CLI (apply/get/describe/logs) · Web (axum) · 5 servidores MCP · research_* │
                └──────────────────────────────────┬────────────────────────────────────────┘
                                                   │ apply / get / watch
┌──────────────────────────────────────────────────▼──────────────────────────────────────────┐
│ chieko-api   envelope KRM + kinds + Condition (+ CustomResource em feature k8s)              │
│ chieko-config KCL embutido (feature kcl) | subprocesso kcl | YAML/JSON                       │
│ chieko-store  ResourceStore: SQLite (resources + events + broadcast) | KubeStore (k8s)       │
│ chieko-reconcile  Reconciler trait + runtime local | adaptador kube Controller (k8s)         │
│ chieko-core   reduce(state, event) → (state', effects)   ← puro, sem tokio                   │
│ chieko-effects EffectRuntime: Local | Pg (SKIP LOCKED) | Restate (opcional)                  │
│   executores: LlmPort (BYOK | harness | replay) · Search · Fetch (SSRF guard) · Classifier   │
│               · MemoryExport (OKF/Skill/Brief) · WasmHost (wasmtime) · McpClient             │
│ chieko-kb     Markdown + FTS5 (contrato do handoff-03)                                       │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

| | **Local** | **Cluster** |
|---|---|---|
| Entrada | `chieko apply -f x.k` ou YAML | `kcl run \| kubectl apply`, ArgoCD CMP, `chieko apply --context k8s` |
| Store de recursos | SQLite (`~/.chieko/state.db`) | API server (CRDs geradas por `crd()`) |
| Watch | `tokio::broadcast` | `kube::runtime::watcher` |
| Reconciler | runtime local (mesmo trait) | `kube::runtime::Controller` (mesmo trait) |
| Event log | SQLite | **Postgres**. Nunca o etcd: tamanho de objeto e churn |
| Effects | `LocalRuntime` | `chieko-worker` (Deployment escalável) + `PgRuntime` |
| KB | diretório + FTS5 | StatefulSet single-writer com PVC (depois, avaliar Postgres FTS) |
| Binários | um só (`chieko`) | o mesmo binário com `--mode=operator \| worker \| web \| mcp` |

## 7. Mínimo viável, em ordem 💭

1. Envelope KRM nos tipos Rust + JSON Schema (`schemars`).
2. `ResourceStore` SQLite com `generation` e `observedGeneration`.
3. **Um** reconciler (`ResearchJob`) dirigindo o redutor + event log.
4. CLI `apply/get/describe`.
5. KCL opcional, com schemas gerados das CRDs e o módulo `chieko-policy`.
6. Plugins WASM: classificador e exportador.
7. Feature `k8s` (CRDs + operator). **Até haver um usuário real de cluster, o modo cluster é só um teste de CI** que
   gera as CRDs e verifica o round-trip dos tipos.

## 8. Riscos

| Risco | Mitigação |
|---|---|
| KCL fora do crates.io, colisão de nomes, `tokio full`, MSRV, Sandbox abaixo de 1.0 | Feature opcional; `git` + `tag`; subprocesso como alternativa; YAML/JSON sempre aceitos |
| `for_stream` do kube é instável e o `k8s-openapi` pesa | Trait próprio; kube só na feature `k8s` |
| WASI 0.3 recente, sem 1.0; `cargo-component` depreciado | WIT versionado por diretório (Zed); começar sem I/O |
| Duas máquinas de estado (FSM + conditions) | `status` = projeção do `fold`, nunca escrito por outra lógica |
| SQLite não escala horizontalmente | No cluster, Postgres para o event log; a KB fica single-writer |
| Excesso de abstração atrasando a migração | Seguir o mínimo viável; a feature `k8s` só depois da paridade do handoff-10 |
