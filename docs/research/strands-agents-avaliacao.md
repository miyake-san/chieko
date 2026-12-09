# Strands Agents SDK no Chieko: como integrar e se faz sentido ou é overkill

> **Data:** 2026-12-09
> **Pedido:** Pesquisa web sobre o **Strands Agents** (SDK/harness), como adicioná-lo ao Chieko, e avaliação crítica se faz sentido adotá-lo ou se seria *overkill*.
> **Método:** Consulta a fontes primárias do Strands Agents (documentação oficial, organização GitHub, PyPI, crates.io) cruzada com o código Python atual do Chieko, as ADRs (`ADR-001`, `ADR-004`, `ADR-005`), o plano de migração para Rust (`docs/rust-migration/`) e as pesquisas recentes de arquitetura (`docs/research/`).

## Como ler

`☑️` indica fato extraído de fonte primária externa ou de arquivo verificado do repositório; `💭` indica recomendação ou inferência de design.

---

## 1. Veredito executivo

💭 **Resumo direto: para o núcleo do Chieko (especialmente no alvo Rust e no caminho MCP-native), adotar o Strands Agents SDK é *overkill* e vai na direção oposta às decisões arquiteturais já tomadas no projeto.**

Três fatos explicam o porquê:

1. **Choque de paradigma de controle:** ☑️ o Strands Agents adota uma filosofia **model-driven**, em que o LLM dirige um loop ReAct autônomo para planejar, chamar ferramentas e decidir quando parar ([strandsagents.com](https://strandsagents.com)). Já o Chieko — tanto na [`ADR-005`](../adr/ADR-005-multi-agent-research-writing-orchestration.md) (Alternativa A: grafo determinístico em código, rejeitando frameworks multi-agente autônomos) quanto na pesquisa do motor em Rust ([`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md)) — escolheu uma **FSM determinística pura `(Estado, Evento) -> (Estado, Vec<Efeito>)`** com event log em SQLite, onde a LLM é apenas um efeito isolado nas bordas, nunca dona do fluxo.
2. **Assimetria no papel MCP e peso de dependências:** ☑️ o Chieko é um **provedor de servidores MCP** (`stdio` hoje; HTTP+auth opcional no futuro — [`ADR-004`](../adr/ADR-004-mcp-transport-and-agent-interoperability.md)), pensado para ser operado por harnesses externos (Claude Code, Copilot, Cursor). O Strands é primariamente um **runtime consumidor de ferramentas/MCP** (`MCPClient`). Em Python, `strands-agents` puxa `boto3`, `botocore`, `opentelemetry-sdk` completo e `watchdog` por padrão ([PyPI `strands-agents`](https://pypi.org/project/strands-agents/)) e usa **Amazon Bedrock como provedor padrão**. Em Rust, a crate `strands` ainda está em **v0.1.0 developer preview**, com risco de breaking changes entre versões `0.x` e exigência de **Rust 1.96+**.
3. **Onde ele *pode* fazer sentido (escopo restrito):**
   - **Como cliente MCP de referência/exemplo em `examples/`**, para testar e demonstrar os 5 servidores MCP do Chieko fora de IDEs.
   - **Ou como adaptador opcional no modo standalone Python (Modo A1 / BYOK)** caso você queira prototipar rapidamente um runner CLI autônomo antes da reescrita Rust — desde que isolado atrás de uma interface (`ArticleGeneratorInterface` / `ResearchEngineInterface`) e **nunca** acoplado ao `chieko-core`, aos servidores MCP ou ao redutor Rust.

---

## 2. O que é o Strands Agents SDK hoje (fatos verificados)

### 2.1 Ecossistema, repositórios e pacotes

☑️ O **Strands Agents** é um ecossistema open-source (licença **Apache-2.0**) mantido pela AWS sob a organização [`github.com/strands-agents`](https://github.com/strands-agents), estruturado em múltiplos repositórios e linguagens:

| Componente | Linguagem | Registro / Repositório | Status e requisitos |
|---|---|---|---|
| **Strands Harness SDK** (`harness-sdk` / `sdk-python`) | Python | PyPI: [`strands-agents`](https://pypi.org/project/strands-agents/) | Produção (`v1.0.0` em jul/2025; `v1.69.0` em dez/2026); requer **Python `>=3.10`** |
| **Strands Tools / Evals / SOPs** | Python | PyPI: `strands-agents-tools`, `strands-agents-evals`, `strands-agents-sops`, `strands-harness` | Pacotes complementares de ferramentas, avaliação, prompts estruturados e harness pronto |
| **TypeScript SDK** | TypeScript | npm: `@strands-agents/sdk`, `@strands-agents/harness` | Produção (repo `sdk-typescript` consolidado no `harness-sdk`) |
| **Rust SDK** | Rust | Crates.io: `strands`, [`strands-agents`](https://crates.io/crates/strands-agents), [`strands-harness`](https://crates.io/crates/strands-harness) | **v0.1.0 developer preview**; requer **Rust `1.96+`** e `tokio`; breaking changes possíveis em `0.MINOR.0` |

☑️ **Dependências obrigatórias do pacote Python (`strands-agents`):** `boto3`, `botocore`, `pydantic`, `mcp`, `httpx`, `pyyaml`, `jsonschema`, `watchdog`, `docstring-parser`, `typing-extensions`, `opentelemetry-api`, `opentelemetry-sdk`, `opentelemetry-instrumentation-threading`. Extras opcionais incluem `[anthropic]`, `[openai]`, `[ollama]`, `[gemini]`, `[litellm]`, `[otel]`.

### 2.2 Arquitetura e primitivos principais

- ☑️ **Agent Loop (ReAct model-driven):** O loop central envia prompt + histórico ao modelo; o modelo decide chamar ferramentas (anotadas com `@tool` em Python ou `#[tool]` em Rust), recebe os resultados de volta e itera até produzir a resposta final. Possui limites de turnos/tokens, cancelamento e estratégias de retry ([strandsagents.com](https://strandsagents.com)).
- ☑️ **Padrões Multi-Agente:**
  1. **Workflow:** pipeline sequencial definido em código.
  2. **Graph (`GraphBuilder`):** grafo direcionado com nós-agente, fan-out/fan-in paralelo, arestas condicionais e ciclos de feedback.
  3. **Swarm (`Swarm`):** agentes colaborativos sem controlador central, com handoffs dinâmicos e memória compartilhada.
  4. **Agents as Tools:** agente orquestrador chama subagentes especialistas encapsulados como `@tool`.
- ☑️ **Hooks e Steering:**
  - *Hooks:* callbacks tipados no ciclo de vida do agente (ex.: `BeforeInvocationEvent`, `BeforeToolCallEvent` em Rust/Python) para logging, guardrails e interceptação de ferramentas.
  - *Steering:* handlers que observam o loop e injetam instruções corretivas dinamicamente (ex.: revisão antes de executar uma tool).
- ☑️ **Session Management:** `FileSessionManager` / `SessionManager` (e `SnapshotSessionManager` / S3) persistem histórico de conversa e estado do agente/multi-agente no disco ou nuvem.
- ☑️ **Provedores de Modelo:** **Amazon Bedrock é o provedor padrão** (exige credenciais AWS ou `AWS_BEARER_TOKEN_BEDROCK` se não for sobrescrito explicitamente). Suporta Anthropic, OpenAI, Gemini, Ollama e LiteLLM via configuração/extras.
- ☑️ **Integração MCP:** Suporte nativo de **cliente MCP** (`MCPClient`) via `stdio_client`, `streamablehttp_client` e `sse_client` (em Rust via feature flag `features = ["mcp"]`). Para *expor* um agente Strands como servidor MCP, utiliza-se camada auxiliar/wrapper (como `FastMCP` ou servidores MCP do ecossistema), não sendo esse o papel primário do SDK.

---

## 3. O estado real do Chieko hoje vs. onde o Strands encostaria

☑️ Pela inspeção direta do código atual do Chieko:

| Camada do Chieko | O que existe no código hoje | Fonte no repositório |
|---|---|---|
| **`packages/core`** | Modelos Pydantic (`KnowledgeItem`, `ResearchSession`, `Source`, `Article`) e interfaces ABC (`ResearchEngineInterface`, `ArticleGeneratorInterface`). `ChiekoConfig` declara `llm_provider`, `llm_model`, `llm_api_key`, **sem nenhum consumidor**. | [`interfaces.py`](../../packages/core/chieko_core/interfaces.py), [`config.py`](../../packages/core/chieko_core/config.py) |
| **`packages/research-engine`** | **Zero chamadas de LLM e zero loops agênticos.** `ResearchSessionManager` (CRUD `aiosqlite`), `SourceCollector` (`httpx` + `BeautifulSoup`), `CitationTracker` (citações em memória) e `ReportGenerator` (Markdown por template). | [`session.py`](../../packages/research-engine/chieko_research_engine/session.py), [`collector.py`](../../packages/research-engine/chieko_research_engine/collector.py), [`reporter.py`](../../packages/research-engine/chieko_research_engine/reporter.py) |
| **`packages/article-generator`** | **Zero chamadas de LLM.** `ArticleGenerator` gera apenas *scaffolding* Markdown via Jinja2 com `<!-- TODO: ... -->`, documentando que LLM deve ser adicionada por subclasse. Sem consumidores em produção. | [`generator.py`](../../packages/article-generator/chieko_article_generator/generator.py), [`templates.py`](../../packages/article-generator/chieko_article_generator/templates.py) |
| **`mcp/*` (5 servidores)** | 18 ferramentas MCP sobre `stdio` (`research-server`, `knowledge-server`, `web-search-server`, `filesystem-server`, `obsidian-server`) usando o SDK oficial `mcp`. | [`ADR-004`](../adr/ADR-004-mcp-transport-and-agent-interoperability.md), [`handoff-07`](../rust-migration/handoff-07-mcp-servers.md) |
| **`apps/cli` e `apps/web`** | CLI Click (`knowledge`, `research`) e FastAPI (`/health`, `/knowledge/*`), 100% determinísticos e sem LLM. | [`main.py`](../../apps/cli/chieko_cli/main.py), [`app.py`](../../apps/web/chieko_web/app.py) |
| **Direção Rust (`docs/rust-migration` + `docs/research`)** | Migração incremental strangler para Rust (paridade primeiro; **ADR-005 fica para pós-paridade**). Núcleo proposto: redutor puro `(State, Event) -> (State, Vec<Effect>)`, log em SQLite, port `LlmPort` na borda, suporte a **Modo A1 (BYOK)** e **Modo B (harness MCP via `research_next`/`research_submit`)**. | [`handoff-10`](../rust-migration/handoff-10-migration-plan.md), [`ldr-rust-fsm`](ldr-rust-fsm-byok-vs-tool-classificador.md), [`durable-execution-restate.md`](durable-execution-restate.md) |

---

## 4. Como adicionar o Strands Agents ao Chieko (se você decidir usar)

Caso você queira integrar o Strands em alguma camada específica, há **três formas possíveis**, da menos invasiva (e mais recomendável) à mais acoplada:

### Opção 1 — Apenas em `examples/` como cliente MCP externo (zero impacto no core)

O Strands entra apenas como consumidor externo dos servidores MCP já existentes do Chieko (`chieko-knowledge-server`, `chieko-research-server`), útil para demos ou testes end-to-end fora do Claude Code/Copilot.

```python
# Exemplo conceitual em examples/workflows/strands_mcp_research.py
from mcp import StdioServerParameters, stdio_client
from strands import Agent
from strands.models.openai import OpenAIModel  # evita default Amazon Bedrock
from strands.tools.mcp import MCPClient

chieko_research_mcp = MCPClient(
    lambda: stdio_client(
        StdioServerParameters(command="uv", args=["run", "chieko-research-server"])
    )
)
chieko_knowledge_mcp = MCPClient(
    lambda: stdio_client(
        StdioServerParameters(command="uv", args=["run", "chieko-knowledge-server"])
    )
)

model = OpenAIModel(model_id="gpt-4o")  # lendo OPENAI_API_KEY do ambiente
agent = Agent(
    model=model,
    tools=[chieko_research_mcp, chieko_knowledge_mcp],
    system_prompt="Use the Chieko MCP tools to research and store grounded notes.",
)
```

- **Impacto no workspace:** nulo (ou um extra opcional `[dependency-groups] examples`). Zero acoplamento nos pacotes principais.

### Opção 2 — Adaptador opcional em Python (`packages/article-generator` ou `apps/cli`)

Se você quiser habilitar geração real de artigos ou execução autônoma no CLI Python atual **sem violar a [`ADR-001`](../adr/ADR-001-modular-platform-architecture.md)** (que exige `chieko-core` leve e interfaces desacopladas):

1. **Dependência opcional (extra), nunca em `packages/core`:**
   Em `packages/article-generator/pyproject.toml` (ou num novo pacote `packages/agent-runner`):
   ```toml
   [project.optional-dependencies]
   strands = [
       "strands-agents[openai,anthropic,ollama]>=1.0.0",
   ]
   ```
2. **Implementar atrás das interfaces de `chieko-core`:**
   - Subclasse `StrandsArticleGenerator(ArticleGeneratorInterface)` que recebe `ChiekoConfig` (`llm_provider`, `llm_model`, `llm_api_key`), instancia o provider correspondente explicitamente (nunca deixando cair no default Bedrock) e usa `Agent` + `structured_output` (ou `GraphBuilder` de 2 nós: `writer` → `critic`) respeitando o padrão *evaluator-optimizer* da [`ADR-005`](../adr/ADR-005-multi-agent-research-writing-orchestration.md).
   - **Não** usar `FileSessionManager` do Strands para persistir sessões de pesquisa — toda persistência continua passando por `ResearchSessionManager` (SQLite) e `KnowledgeVault` (Markdown) para respeitar a [`ADR-002`](../adr/ADR-002-persistent-memory-and-storage.md).
3. **Atenção a `mypy --strict` e `ruff`:** o [`pyproject.toml`](../../pyproject.toml) raiz impõe `mypy strict = true` e regras `ANN`; o wrapper deve isolar tipos do SDK dentro do adaptador para não vazar `Any` para os modelos de domínio.

### Opção 3 — Adaptador opcional em Rust (`crates/chieko-llm-strands` atrás de feature flag)

No plano da futura reescrita Rust ([`handoff-10`](../rust-migration/handoff-10-migration-plan.md) e [`arquitetura-componentizada-k8s-kcl.md`](arquitetura-componentizada-k8s-kcl.md)):

1. Adicionar em um crate adaptador separado (ex.: `crates/chieko-agent-strands`), **nunca** em `chieko-core` nem dentro do redutor da FSM:
   ```toml
   [dependencies]
   strands = { version = "0.1", features = ["mcp"] } # exige Rust 1.96+
   tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
   ```
2. Implementá-lo exclusivamente atrás do trait `LlmPort` / `EffectRuntime` para execução local no **Modo A1 (BYOK)**, mantendo a FSM pura controlando transições, orçamento e event log em SQLite.

---

## 5. Faz sentido ou é Overkill? Análise contra os requisitos do Chieko

| Critério do Chieko | O que o Strands Agents entrega | Avaliação para o Chieko |
|---|---|---|
| **Controle de fluxo (ADR-005 + `ldr-rust-fsm`)** | Loop ReAct *model-driven*; `GraphBuilder` tem nós-agente autônomos e `Swarm` faz handoffs livres | **Conflito direto (Overkill / anti-padrão).** A ADR-005 exige pipeline determinístico em código com *quality gates* não opcionais (cite-check obrigatório) e proíbe explicitamente *black-box agent swarms* (R5). A arquitetura Rust vai além: o loop inteiro é um redutor puro sem I/O para garantir replay bit a bit. |
| **Desacoplamento de SDK (ADR-005 C2)** | Framework opinado com abstrações próprias (`Agent`, `HookProvider`, `SessionManager`, `GraphBuilder`) | **Risco de lock-in.** A restrição C2 da ADR-005 alerta explicitamente que SDKs de agentes mudam rápido e o núcleo não deve ficar preso às abstrações de um framework. |
| **Interoperabilidade MCP (ADR-004 + Modo B)** | Excelente `MCPClient` (consumidor); suporte a servidor MCP é secundário/externo | **Inversão de papel.** Nos harnesses (Claude Code, Copilot, Cursor), o *próprio harness* já é o agente que chama as tools do Chieko. Colocar um loop Strands dentro de um servidor MCP do Chieko cria "um agente dirigindo outro agente" (risco já citado na ADR-005 Alternativa B) e bloqueia o Modo B (`research_next`/`research_submit`). |
| **Local-first e peso de dependências (ADR-001 C2/C5)** | Python puxa `boto3` + `botocore` + `opentelemetry-sdk` + `watchdog` e assume Bedrock por padrão | **Overkill pesado.** Para um CLI/MCP local em SQLite + Markdown com ~3.2k LOC totais, `boto3`/`botocore` + stack OTel completa inflam instalação, cold start e superfície de configuração sem necessidade quando o usuário só quer OpenAI, Anthropic ou Ollama local. |
| **Persistência e replay (`durable-execution-restate.md`)** | `FileSessionManager` grava arquivos de sessão próprios do agente | **Conflito de fonte da verdade.** O Chieko já definiu Markdown + SQLite (`ADR-002`) e um único event log append-only em SQLite. Manter o estado de sessão do Strands ao lado do SQLite cria dois logs concorrentes. |
| **Migração para Rust (`handoff-10`)** | Crate `strands` em **v0.1.0 developer preview**, requer **Rust 1.96+** | **Prematuro + Scope Creep.** O `handoff-10` proíbe explicitamente misturar features da ADR-005 antes da paridade Python→Rust. Adotar um SDK `0.1.0` com MSRV `1.96+` adiciona risco de churn numa migração que já quer manter dependências enxutas. |
| **Prototipação rápida de cliente/runner BYOK** | 10–20 linhas para ligar LLM + `MCPClient` + tools | **Único ponto positivo real.** Bom para testar os servidores MCP do Chieko em `examples/` ou validar um protótipo rápido em Python sem escrever loop de tool-calling à mão. |

---

## 6. Recomendações práticas para o Chieko

1. 💭 **Não adote o Strands Agents no núcleo (nem em Python, nem na reescrita Rust).** Ele resolve o problema errado para o Chieko: oferece um *runtime agêntico autônomo* onde o Chieko precisa de um *motor determinístico de pesquisa e memória* exposto via MCP e event-sourced em SQLite.
2. 💭 **Se precisar de LLM no Python atual (antes do corte para Rust):**
   - Use chamadas diretas e finas (`httpx`, ou `openai` / `anthropic` atrás de um port próprio de ~1–2 métodos) dentro de um adaptador para `ArticleGeneratorInterface` ou do workflow determinístico da ADR-005.
   - Se quiser validar os servidores MCP do Chieko com um agente externo fora do Claude/Copilot, use o Strands **apenas em `examples/`** como cliente `MCPClient` (Opção 1).
3. 💭 **Na arquitetura Rust (alvo principal):**
   - Mantenha o plano já validado em [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md) e [`durable-execution-restate.md`](durable-execution-restate.md): FSM pura + event log SQLite + trait `LlmPort` implementado diretamente com `reqwest` (OpenAI, Anthropic, Ollama) para o Modo A1 (BYOK) e ferramentas `research_next`/`research_submit` para o Modo B (harness MCP).
   - Reavalie o `strands` em Rust apenas se um dia o Chieko precisar de um *sub-runner autônomo exploratório* isolado atrás de `LlmPort` **e** quando a crate sair de `0.1.0` preview.

---

## 7. Referências

### Fontes externas (primárias)
- Strands Agents — Documentação oficial (Agent Loop, Workflows/Graph/Swarm, Hooks, Steering, Session Management, Model Providers, MCP): <https://strandsagents.com>
- Strands Agents — Organização oficial no GitHub (`harness-sdk`, `sdk-python`, `sdk-rust`, `tools`, `evals`, `agent-sop`): <https://github.com/strands-agents>
- PyPI — Pacote Python `strands-agents`: <https://pypi.org/project/strands-agents/>
- Crates.io — Crates Rust [`strands-agents`](https://crates.io/crates/strands-agents) e [`strands-harness`](https://crates.io/crates/strands-harness)

### Fontes internas do Chieko
- [`ARCHITECTURE.md`](../../ARCHITECTURE.md)
- [`pyproject.toml`](../../pyproject.toml)
- [`ADR-001`](../adr/ADR-001-modular-platform-architecture.md) · [`ADR-004`](../adr/ADR-004-mcp-transport-and-agent-interoperability.md) · [`ADR-005`](../adr/ADR-005-multi-agent-research-writing-orchestration.md)
- [`handoff-05-research-engine.md`](../rust-migration/handoff-05-research-engine.md) · [`handoff-06-article-generator.md`](../rust-migration/handoff-06-article-generator.md) · [`handoff-10-migration-plan.md`](../rust-migration/handoff-10-migration-plan.md)
- [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md) · [`durable-execution-restate.md`](durable-execution-restate.md) · [`arquitetura-componentizada-k8s-kcl.md`](arquitetura-componentizada-k8s-kcl.md)
