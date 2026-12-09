# LDR em Rust com máquina de estados determinística: BYOK vs. tool MCP e classificador no fluxo

> **Data:** 2026-12-09 · **Método:** deep research com 5 frentes de busca, 21 fontes lidas, 100 afirmações
> extraídas, 25 verificadas por votação adversarial de 3 votos (20 confirmadas, 5 refutadas) e 2 checagens
> manuais complementares (LiteLLM/Jev e MCP SEP-2577).
> **Contexto:** Chieko em reescrita para Rust (ver [`docs/rust-migration/`](../rust-migration/README.md)).
> **Documento irmão:** [`Implementação do LDR em Rust.md`](Implementação%20do%20LDR%20em%20Rust.md) é uma pesquisa
> anterior, mais longa e sem verificação adversarial. A §7 cruza as conclusões dos dois.
> **Revisão 2026-12-09 (tarde):** corrigido após nova verificação adversarial, ver
> [`validacao-das-pesquisas.md`](validacao-das-pesquisas.md). As correções estão marcadas com *(rev.)*.

## Como ler este documento

Cada afirmação tem um marcador de força da evidência:

| Marca | Significado |
|---|---|
| ✅ | Verificada: votação 3-0 contra a fonte primária |
| ☑️ | Extraída de fonte primária ou relida manualmente, mas fora da votação |
| 💭 | Inferência de design, minha, sem fonte que a comprove |
| ❌ | Refutada na verificação, não usar |

---

## 1. Resposta curta

1. **Dá para fazer, e o desenho certo é uma *functional core* determinística mais *effects* registrados.**
   - O processo inteiro (plano, buscas, dedup, fetch, ranqueamento, citações, montagem, budgets, retries) vira
     um redutor puro `(Estado, Evento) → (Estado, Vec<Efeito>)`.
   - LLM, rede e classificador são *efeitos* executados fora do redutor. O resultado de cada um volta como
     evento gravado num log em SQLite.
   - Com o log, qualquer pesquisa é reprodutível bit a bit e retomável depois de um crash, mesmo com a LLM
     sendo não determinística. O que se reproduz é a *resposta gravada*, não a chamada.
   - O padrão existe em Rust:
     - Duroxide (orquestração determinística + *activities*) ✅
     - statig (FSM orientada a eventos externos) ✅
     - VCR do assay-core (gravação e replay de LLM por hash JCS) ✅
   - Todos estão em pré-1.0 ou preview. Por isso recomendo **implementar o núcleo à mão** e usar esses
     projetos só como referência.

2. **A comparação "BYOK/assinatura no app" vs. "só tool, o harness escreve o relatório" está correta, com três
   correções:**
   - **"Assinatura" não quer dizer a mesma coisa nos dois lados:**
     - Revender modelos dentro da sua própria assinatura é legítimo, mas aí você paga a API e assume o risco de
       margem.
     - Usar a assinatura de consumidor do usuário (Claude Pro/Max) num app de terceiros é **proibido pela
       Anthropic** ✅.
     - A OpenAI tem um caminho oficial, *Sign in with ChatGPT*, que exige aprovação para apps comerciais ☑️.
   - **No modelo "só tool", não conte com o MCP Sampling.** Ele foi **descontinuado** pela SEP-2577 (status
     *Final*), com janela de compatibilidade de 1 ano ☑️. *(rev.)* A SEP entrou na revisão **2026-07-28** do spec,
     publicada em 28/07/2026 e hoje a `latest`. Pela SEP-2596, a remoção só pode acontecer a partir de cerca de
     07/2027. Entre os grandes clientes, só o VS Code tinha suporte, marcado como experimental. O Claude Code nunca
     teve suporte: a issue #1785 continua aberta.
   - **O melhor é um híbrido com um único núcleo**, e há precedente: o próprio LDR já é app BYOK e servidor MCP
     ao mesmo tempo ✅. 💭 A forma de unificar sem sampling é a FSM *suspender* nos estados de LLM. No modo
     standalone, um executor BYOK resolve a chamada. No modo tool, o harness resolve, lendo o pedido numa tool e
     devolvendo a resposta em outra.

3. **Sobre o classificador: o "Jev" foi identificado, mas é um roteador de complexidade hospedado e não open
   source.**
   - O Jev é o classificador de decisão da **TypeSafe**, usado no LiteLLM Auto Router para escolher um *tier*
     de modelo (SIMPLE/MEDIUM/COMPLEX/REASONING) ☑️.
   - Os equivalentes abertos são:
     - **Laya** (Apache-2.0, cerca de 322M a 421M de parâmetros, ModernBERT/mmBERT) ✅;
     - **Bespoke Nimble** (adaptadores LoRA de 9B e um modelo de 27B). *(rev.)* A licença muda por versão: a v1 e
       a v2 são Apache-2.0, a v3 e a v4 (27B) são **CC-BY-NC-4.0, não comerciais** ✅.
   - Para o Chieko, um roteador estilo Jev só agrega num ponto: escolher a profundidade da pesquisa ou o tier do
     modelo. O ganho maior está em **classificadores especializados** em três pontos:
     - um *reranker* cross-encoder no lugar do filtro de relevância por LLM do LDR ✅☑️
     - um detector de *prompt injection* no conteúdo web baixado ☑️
     - NLI para checar afirmações contra as fontes 💭
   - Todos rodam localmente em Rust via `ort`/fastembed-rs ☑️.

---

## 2. O que o LDR é, e o que não copiar

### 2.1 Arquitetura documentada

- ✅ O motor de pesquisa tem **quatro componentes**: *Strategy Selector*, *Question Generator* (interface
  `BaseQuestionGenerator`), *Search Executor* e *Report Synthesizer*. A orquestração fica em
  `AdvancedSearchSystem` (`search_system.py`).
  - O doc de arquitetura é de **dezembro de 2024**. Ele cita "5 estratégias" sem dar os nomes, então está
    defasado em relação ao código.
- ✅ São **mais de 30 engines de busca** atrás de `BaseSearchEngine`.
  - Cada engine declara flags de capacidade: `is_public`, `is_scientific`, `is_local`, `is_news`, `is_code`,
    `is_lexical` e `needs_llm_relevance_filter`.
  - `run()` devolve `{title, link, snippet}`.
- ✅ **O filtro de relevância é um passo de LLM**:
  - roda por engine, em lotes de 5 resultados, com até 10 lotes em paralelo;
  - a resposta são índices em texto livre, extraídos por regex, sem saída estruturada.
  - É o principal ponto não determinístico *evitável* do LDR.
- ✅ **A estratégia padrão, `langgraph-agent`, é agêntica.** O próprio README diz que *"the LLM decides what to
  search, which specialized engines to use ... and when to synthesize"*. Os modos de pipeline continuam
  existindo: Quick Summary, Detailed Research, Report Generation e Document Analysis.
- ✅ Provedores BYOK:
  - locais: Ollama, llama.cpp, LM Studio;
  - nuvem: OpenAI, Anthropic, Gemini, OpenRouter, Requesty;
  - endpoints compatíveis com OpenAI e com Anthropic Messages.
  - As chaves ficam criptografadas no banco de cada usuário.
- ✅ **Servidor MCP stdio** (só para uso local, sem autenticação e sem rate limit):
  - `search` devolve resultados crus, sem LLM.
  - `quick_research`, `detailed_research`, `generate_report` e `analyze_documents` usam o LLM *do LDR*.
    *(rev.)* Levam de 30 s (`analyze_documents`) a 30 min (`generate_report`).
  - Também há `list_search_engines`, `list_strategies` e `get_configuration`.

### 2.2 O que a verificação derrubou

Quatro descrições do loop do LDR foram **refutadas (0-3)**. Não use estas como especificação:

- ❌ "O loop é uma FSM com uma única aresta condicional de volta."
- ❌ "A estratégia gera perguntas, busca e sintetiza, e as LLMs só ficam nesses dois pontos."
- ❌ "Citações em duas fases: o relatório é gerado primeiro e as citações são anexadas depois."
- ❌ "São 32 estratégias atrás de `BaseSearchStrategy`."

*(rev.)* Sobre as 32 estratégias: o `docs/architecture/OVERVIEW.md` diz literalmente "32 Search Strategies", mas
o código atual tem 5 arquivos em `strategies/` (focused_iteration, langgraph_agent, news, source_based,
topic_organization) mais `followup/`. Quem está defasado é o OVERVIEW. O "5" do doc de dez/2024 é o que bate com o
código.

**Consequência:** a mecânica exata do loop iterativo do LDR **não está bem documentada**. Para replicar um modo
específico, leia o código da estratégia, por exemplo `source_based`. Não se guie pelo doc.

### 2.3 Postura recomendada 💭

O LDR serve de **referência de domínio** (engines, modos, formato de saída). **Não** serve de modelo de
controle. As duas coisas que o Chieko quer eliminar são justamente os pontos centrais do LDR:

- o agente decidir o fluxo;
- a LLM filtrar relevância.

Porte os modos de pipeline, não o `langgraph-agent`.

---

## 3. Arquitetura Rust: núcleo determinístico, LLM só nas bordas

### 3.1 Princípio

O núcleo é um redutor puro, sem I/O, sem relógio e sem RNG. Tudo o que é não determinístico, ou que fala com o
mundo, é um `Effect`. O executor roda cada efeito e devolve o resultado como `Event`. O log de eventos é a fonte
da verdade.

```text
          ┌──────────────────────── núcleo puro (determinístico) ───────────────────────┐
 Event ──▶│ reduce(state, event, cfg) -> (state', Vec<Effect>)                           │──▶ Effects
          │ planejamento · budgets · dedup · ranking por regra · citações · montagem     │
          └──────────────────────────────────────────────────────────────────────────────┘
                 ▲                                                         │
                 │ eventos gravados (SQLite, append-only)                  ▼
          ┌──────┴─────────────────────── executor (shell) ───────────────────────────┐
          │ LlmPort (BYOK | harness | replay) · SearchPort · FetchPort · ClassifierPort │
          └─────────────────────────────────────────────────────────────────────────────┘
```

- ✅ É o mesmo contrato da **Duroxide**, o runtime da Microsoft, embutido sobre Tokio, com Provider em SQLite ou
  Postgres. A documentação diz: *"Orchestrations must be deterministic — they coordinate, they don't do I/O ...
  Activities are where side effects happen ... the runtime replays that history to rebuild in-memory state"*.
- ✅ O **statig** atende "enum de estados + transições explícitas". Cada handler recebe um evento externo e
  devolve `Handled`, `Transition` ou `Super`. O crate tem superestados, armazenamento por estado, feature
  `async` e o hook `before_transition` para registrar transições. Ele não faz persistência.

### 3.2 Estados sugeridos 💭

| Estado | Determinístico? | Efeitos emitidos | Sai para |
|---|---|---|---|
| `Planning` | Regra decide o modo. A LLM pode só *propor* subperguntas. | `CallLlm(GenerateQuestions)` (opcional) | `Searching` |
| `Searching{iter}` | sim | `Search{engine, query}` × N, roteado pelas flags de capacidade | `Deduplicating` |
| `Deduplicating` | sim: URL canônica + hash de conteúdo | — | `Ranking` |
| `Ranking` | sim, se o classificador for tratado como efeito gravado | `Classify(Rerank)` | `Fetching` |
| `Fetching` | sim: allowlist, guarda SSRF, limite de bytes e timeouts | `Fetch{url}` × K | `Screening` |
| `Screening` | sim | `Classify(Injection)` por chunk | `Assessing` |
| `Assessing` | A **regra** decide. A LLM só responde a pergunta estruturada. | `CallLlm(GapCheck)` → `{need_more: bool, questions: [..]}` | `Searching{iter+1}` ou `Synthesizing` |
| `Synthesizing` | não (LLM) | `CallLlm(Synthesize{evidence_pack})` | `Verifying` |
| `Verifying` | sim: todo `[n]` resolve para uma fonte. NLI opcional. | `Classify(Nli)` (opcional) | `Persisting` ou `Synthesizing` (1 retry) |
| `Persisting` | sim | `WriteVault` / `WriteDb` | `Done` |
| `Failed{reason}` | sim | — | — |

Regras que garantem o determinismo:

- **A LLM nunca escolhe a transição.** Ela devolve *dados* com JSON schema (por exemplo, `need_more`). A
  transição é uma função pura desses dados e dos budgets: `iter < max_iter`, `fontes < max_sources`,
  `tokens < budget`.
- **Os budgets ficam no estado**, não em contadores globais. Um retry é um *evento* (`EffectFailed{attempt}`) com
  política fixa. Nada de sleep aleatório. Se precisar de jitter, derive de uma seed gravada.
- **Ordem estável em tudo:** `IndexMap`/`BTreeMap`, ordenação total com desempate por `source_id`, nunca
  `HashMap` na saída. No Python de hoje isso já falha em `AG-1` e `CitationTracker` (handoffs 05 e 06).
- **O relógio é injetado.** A data do relatório vem de um evento `Started{at}`. O mesmo vale para o
  `ReportGenerator` de hoje (handoff 05).

### 3.3 Esboço de tipos 💭

```rust
pub enum Effect {
    CallLlm { call_id: CallId, req: LlmRequest },            // não determinístico → gravado
    Search  { call_id: CallId, engine: EngineId, query: String },
    Fetch   { call_id: CallId, url: Url },
    Classify{ call_id: CallId, kind: ClassifierKind, inputs: Vec<String> },
    Persist (PersistOp),
}

pub enum Event {
    Started { at: DateTime<Utc>, question: String, cfg: ResearchConfig },
    LlmReplied   { call_id: CallId, output: serde_json::Value }, // já validado contra o schema
    SearchReturned { call_id: CallId, hits: Vec<Hit> },
    Fetched      { call_id: CallId, doc: FetchedDoc },
    Classified   { call_id: CallId, scores: Vec<f32>, model: ModelFingerprint },
    EffectFailed { call_id: CallId, attempt: u32, error: EffectError },
}

/// Puro: sem async, sem I/O. Testável com proptest e snapshot (insta).
pub fn reduce(s: &ResearchState, e: &Event) -> Result<(ResearchState, Vec<Effect>), Invariant>;
```

- O `CallId` é derivado de forma determinística: `hash(session_id, estado, índice)`. Isso dá idempotência para
  o retry, um ponto que a própria Duroxide pede: *"A retry can repeat an external effect"* ✅.
- Retomar depois de um crash é fazer `fold` dos eventos do log e reemitir os efeitos pendentes cujo `call_id`
  ainda não tem resposta.

### 3.4 Fronteira da LLM: gravação e replay

- ✅ Precedente em Rust: o **VCR do assay-core 3.9.1**.
  - Tem 5 modos, e `ReplayStrict` é o padrão de CI.
  - O fingerprint é SHA-256 sobre método, URL normalizada e corpo canonicalizado em **RFC 8785 (JCS, `serde_jcs`)**.
  - *(rev.)* O cassette não guarda headers. O `ScrubConfig` existe, mas não é aplicado na gravação.
  - Limitações: só implementa POST JSON e só *rotula* OpenAI e Anthropic (o resto vira "unknown"). A normalização de
    URL é fraca e há fallback não canônico.
- ☑️ O **cagent** (Docker) faz o mesmo em YAML e ensina duas coisas:
  - **normalizar IDs aleatórios** (os tool-call IDs da OpenAI) antes de casar o request;
  - remover `Authorization`/`X-Api-Key` antes de gravar o cassette.
- 💭 **Recomendação:** gravar **acima do trait `LlmPort`**, não no HTTP.
  - A chave é `sha256(JCS({provider, model, messages, schema, temperature, seed, max_tokens}))`.
  - Assim, um replay vale para qualquer provedor, local (Ollama) incluso, e o próprio log de eventos já é o
    cassette.
  - `temperature=0` e `seed` reduzem a variância, mas **não garantem** determinismo nos provedores. O que garante
    é o replay. *(rev.)* Situação verificada por provedor:
    - **OpenAI:** `seed` é *Deprecated*/Beta, *"Determinism is not guaranteed"*.
    - **Anthropic:** não tem `seed`. `temperature`, `top_p` e `top_k` foram **removidos na API 2026-10-21** (400 se
      enviados).
    - **Gemini:** `seed` é *best effort*, e `temperature` é ignorada a partir do Gemini 3.6 Flash.
    - **Ollama:** tem `seed`, sem promessa de determinismo.
    - Consequência: o `LlmPort` omite parâmetros por provedor e modelo, e a chave de replay usa o request
      *efetivamente enviado*.
- 💭 A **validação em duas camadas** já faz parte do redutor:
  - JSON schema (sintaxe);
  - invariantes de domínio, por exemplo "toda citação aponta para um `source_id` existente".
  - Uma saída inválida gera `EffectFailed`, com política de retry fixa.

### 3.5 Crates

| Uso | Escolha | Situação |
|---|---|---|
| FSM | enum e redutor à mão. Opcional: `statig` 0.4.x | ✅ statig pré-1.0 |
| Durable execution | event log próprio em SQLite. Alternativas: **Duroxide** 0.2.1 (MIT; Postgres via `duroxide-pg`) e Restate (ver [`durable-execution-restate.md`](durable-execution-restate.md)) | ✅ Duroxide em *preview* |
| Grafo e checkpoint estilo LangGraph | `juncture` (só como inspiração) | ✅ *(rev.)* v0.4.0 (2026-10-08), Apache-2.0, "early stage", 161 downloads no total, sem replay de LLM |
| Gravação e replay | implementação própria no padrão assay-core VCR, com `serde_jcs` + `sha2` | ✅ |
| Reranker e embeddings | `fastembed` (fastembed-rs, Apache-2.0, sobre `ort`) | ☑️ |
| Classificadores ONNX genéricos | `ort` + `tokenizers` | ☑️ |
| MCP | `rmcp` (ver handoff 07) | ver migração |
| Clientes de LLM (`rig`, `genai`, `async-openai`, `swiftide`, `langchain-rust`) | **não verificados** nesta pesquisa | pendente |

---

## 4. Modelos de produto: app BYOK/assinatura vs. tool de pesquisa

### 4.1 Matriz

| Critério | **A1. App com BYOK** | **A2. App com modelos na assinatura do app** | **B. Só tool (MCP), o harness escreve o relatório** |
|---|---|---|---|
| Quem paga a inferência | o usuário, com a própria API key | **você**, com risco de margem em uso pesado 💭 | o usuário, com o plano do harness |
| Assinatura de consumidor do usuário (Claude Pro/Max) | **proibido** ✅ | não se aplica | **permitido**, porque o usuário roda o binário oficial do Claude Code ✅ |
| *Sign in with ChatGPT* | possível. Exige aprovação para app comercial; open source segue a documentação ☑️ | não se aplica | não se aplica |
| Controle do relatório (prompt, formato, citações) | total | total | **parcial**: depende do modelo e do prompt do harness |
| Reprodutibilidade | total, via replay do log | total | o lado da tool é determinístico; a síntese não é reprodutível |
| Privacidade e local-first | máxima com Ollama | dados passam pelo seu backend | depende do harness, quase sempre nuvem |
| Complexidade | média: multi-provedor e cofre de chaves | **alta**: billing, cotas, abuso, backend | **baixa** no começo |
| Limite de saída | não há | não há | ✅ Claude Code: acima de 50.000 caracteres o resultado vai para um arquivo; até 500.000 com `_meta["anthropic/maxResultSizeChars"]`; erros truncados em cerca de 11.000 caracteres; HTTP/SSE falha acima de 16 MiB |
| Pesquisas longas (10 a 30 min, como no LDR) | sem problema | sem problema | *(rev.)* Tasks virou extensão oficial no spec 2026-07-28. O Claude Code suporta desde a v2.1.304 (CLI) e a v2.1.331 (VS Code/Desktop). Continua opt-in. 💭 Padrão: `start` → `status` → `result`; Tasks como otimização. Em stdio o idle timeout é de 30 min, e notificações de progresso o renovam |
| Risco de compliance | armazenar chaves de terceiros | ToS de revenda do provedor e PCI/billing | baixo |

### 4.2 Pontos que a verificação confirmou ou corrigiu

- ✅ **A Anthropic proíbe** que terceiros ofereçam login Claude.ai ou encaminhem requests com credenciais de
  Free/Pro/Max/Ultra. Ela também proíbe coletar ou intermediar esses tokens. Para apps de terceiros, o caminho é
  API key do Console ou nuvem (Bedrock, Vertex, Foundry).
  - ✅ Segundo o The Register (fev/2026), a regra foi aplicada. *(rev.)* O OpenCode removeu o suporte a chaves
    Pro/Max **e também a API keys Claude**, e o commit cita "anthropic legal requests".
  - ☑️ *(rev.)* Desde 04/04/2026, o uso de assinatura por apps de terceiros passa a consumir **"extra usage" pago**,
    não a cota do plano. Para o Chieko, isso não muda nada: o caminho continua sendo API key.
  - ☑️ *(rev.)* O **Google** também proíbe usar tokens OAuth do Antigravity/Gemini CLI fora do runtime oficial e
    proíbe usar o harness *"as a raw model proxy for an outside agent loop"*. Modo headless e MCP são permitidos.
    💭 O modo B do Chieko é uma tool chamada pelo agente, não um loop externo dirigindo o modelo, então fica dentro
    das regras.
- ✅ **A OpenAI vai no sentido contrário.** O *Sign in with ChatGPT* deixa planos Go/Plus/Pro/Business pagarem a
  inferência num app participante, que pode cobrar pela própria assinatura à parte. O app recebe nome, e-mail e foto
  do usuário. *(rev.)* O lançamento foi *"with a limited set of partners"*: app comercial entra por formulário de
  interesse, e open source pelas docs, em preview com client ID. O uso sai de um saldo compartilhado entre
  ChatGPT e Codex, com limite semanal por app; ao estourar, o app recebe HTTP 429.
- ❌ "Com sampling, o modelo B dispensa BYOK" foi **refutada (1-2)**.
- ☑️ **O MCP Sampling foi descontinuado.**
  - A SEP-2577 (status *Final*, criada em 2026-04-14) descontinua `sampling/createMessage`, `roots/*` e
    `logging/*`.
  - Os recursos continuam funcionando nas versões publicadas até 1 ano depois. Versões posteriores podem
    removê-los.
  - A alternativa oficial é: *"Servers that need LLM capabilities can integrate directly with LLM provider
    APIs"*. Ou seja, **BYOK no servidor**.
- ✅ As **extensões MCP** (Apps, Tasks, Skills, Events) são opt-in e têm suporte parcial nos clientes. O
  servidor precisa funcionar só com tools, resources e prompts.
- ✅ Há **precedente de B "puro"**: o `reading-plus-ai/mcp-server-deep-research` tem zero tools e zero LLM, só um
  *prompt* que manda o LLM do cliente pesquisar. É o extremo oposto do Chieko: custo zero, mas sem controle de
  coleta, dedup ou reprodutibilidade.

### 4.3 Recomendação: híbrido com um só núcleo, começando por B

💭 A FSM da §3 já separa "o que pedir à LLM" (`Effect::CallLlm`) de "quem responde". Isso permite trocar o
**executor da LLM** sem tocar no núcleo:

| Modo | Quem resolve `CallLlm` | Superfície |
|---|---|---|
| **B: tool**, a fase 1 | o **harness**. A tool devolve o pedido (prompt + schema + evidence pack) e o harness responde chamando `research_submit`. | `research_start`, `research_next` (devolve o próximo efeito pendente ou o evidence pack), `research_submit` (resposta da LLM), `research_status`, `research_result` |
| **A1: standalone BYOK** | `LlmPort` com a chave do usuário: OpenAI, Anthropic API, OpenRouter, Ollama | CLI/web do Chieko |
| **Replay/CI** | o log de eventos | testes |

Por que isso funciona:

- O modo B não usa sampling (descontinuado) nem depende de Tasks (opt-in). *(rev.)* No spec 2026-07-28, o
  **MRTR** (`InputRequiredResult`) substituiu os pedidos iniciados pelo servidor. Ele só transporta elicitation e
  roots, não completions, o que confirma `research_next`/`research_submit` como o caminho para o harness executar a
  LLM. O mesmo spec tornou o protocolo stateless e prevê *handles* explícitos emitidos pelo servidor (SEP-2567).
  Nesse desenho, o `session_id` da pesquisa faz esse papel.
- O relatório no modo B é gerado pelo harness, mas a coleta, o ranqueamento, as citações e a verificação
  (`Verifying`) continuam no Chieko. Assim, as citações são validadas de forma determinística mesmo quando quem
  escreve é o harness.
- Cada resposta de tool fica **abaixo de 50.000 caracteres** ✅. Os textos completos ficam na knowledge base
  (Markdown/SQLite) e entram por `source_id` ou paginação.

A2 (modelos na assinatura do app) **fica para depois**. Ela exige backend de billing e cotas e muda o perfil de
risco do projeto. Hoje o Chieko é local, stdio-first (ADR-004).

### 4.4 Armazenamento de chaves BYOK 💭

Não houve verificação nesta pesquisa. A prática a validar é:

- keychain do SO (crate `keyring`) como padrão;
- fallback para variável de ambiente;
- nunca gravar a chave em `.env` versionado, cassette ou log de eventos. O padrão de remover headers vem do
  cagent ☑️.

O LDR usa criptografia por usuário no banco ✅. Para o Chieko, que é local e de um só usuário, o keychain é mais
simples e mais seguro.

---

## 5. Classificador no fluxo

### 5.1 O que é o "Jev" ☑️

Fonte: documentação do LiteLLM (*decision classifiers*) e README do Nimble.

- O **Jev** é da **TypeSafe** e só roda **hospedado** (`provider: jev`, `model: jev-latest`, `TYPESAFE_API_KEY`).
  A documentação avisa que *"Jev calls can incur TypeSafe charges"*. O README do Nimble diz literalmente
  *"Jev is not open."*
- **Função:** classifica cada request num **tier de complexidade** (`SIMPLE`/`MEDIUM`/`COMPLEX`/`REASONING`), e o
  LiteLLM encaminha para o modelo daquele tier. É um **roteador**. Não faz relevância, rerank nem detecção de
  injection.
- Ele usa o *System One decision protocol* (`POST /v1/systemone`): perguntas tipadas (escolha ou booleano), com
  resposta em um passo e probabilidades por opção, sem raciocínio escrito.
- **Alternativas abertas e self-hosted no mesmo endpoint `POST /v1/systemone`.** *(rev.)* O Laya documenta 4
  diferenças: contexto compartilhado, limite de 100 opções, descrição obrigatória dos níveis e outra fórmula de
  `confidence`.
  - **Laya** (`convaiinnovations/laya`, Apache-2.0). Checkpoints `english` (ModernBERT-large, cerca de 421M),
    `multilingual` (mmBERT-base, cerca de 322M) e `typed-decisions`. Servido por `laya-serve`.
  - **Bespoke Nimble** (`bespokelabs/Bespoke-Nimble-9B`, **adaptador LoRA** sobre Qwen3.5-9B, até 27B no
    `Nimble-v4-max`). Cerca de 18 GB sem quantização. *(rev.)* `ollama pull nimble` instala a v2 (Apache-2.0). A v3 e
    a v4 são **CC-BY-NC-4.0**, ou seja, não comerciais.
- **Benchmarks:** só há números dos próprios fornecedores, em testes estreitos:
  - Nimble: Jev 1.13.0 com 93,2% contra Nimble-9B com 90,1%, em 324 exemplos ✅;
  - Laya *(rev.)*: 87,5% no banking77 (924 linhas held-out), mas **com um reader de 4B e depois de aprender com
    4.928 linhas**. O Jev 1.14 tem 79,4% "as shipped" e 85,7% com exemplos. A comparação não é equivalente e não
    mede o checkpoint de 421M.
  - O LiteLLM não publica acurácia e recomenda medir no seu próprio tráfego.
- **Operação:** o timeout padrão é 3.000 ms, e a documentação diz que um modelo em CPU pode precisar de muito
  mais. Em caso de falha, o fallback é uma heurística, e há circuit breaker com 30 s de recuperação.

### 5.2 Onde um classificador agrega no Chieko

| Ponto do fluxo | Tipo | Agrega? | Evidência | Observações |
|---|---|---|---|---|
| `Ranking`: relevância das fontes | cross-encoder reranker (bge-reranker-base/v2-m3, jina-reranker-v2-multilingual, ms-marco-MiniLM) | **Sim, prioridade 1** | ✅ o LDR usa LLM aqui. ✅ *(rev.)* O fastembed-rs traz bge-reranker-base, bge-reranker-v2-m3 e jina v1-turbo/v2-multilingual. O **ms-marco-MiniLM não está incluído**; para ele, use `ort` direto ou `cross-encode-rs` | Troca a chamada de LLM mais repetitiva e menos estruturada do LDR por um score numérico estável. O corte por limiar fica no redutor. |
| `Screening`: injection em páginas baixadas | Prompt Guard 86M (DeBERTa-v2: BENIGN/INJECTION/JAILBREAK) ou outro DeBERTa | **Sim, prioridade 2** | ☑️ | Conteúdo web vai parar no prompt da síntese, e no modo B no contexto do harness. Ver custos na §5.3. |
| `Verifying`: afirmação contra fonte | NLI (entailment) | **Provável** | 💭 sem fonte verificada | Rejeita citações que não sustentam a frase. Trata a alucinação de citação de forma determinística. |
| `Planning`: profundidade e modo, ou tier de modelo | roteador estilo Jev (Laya) | **Opcional, depois** | ☑️ | Útil no A1/A2 para gastar menos com BYOK. No B, quem escolhe o modelo é o harness. Uma regra simples (tamanho e tipo da pergunta) deve vir antes. |
| Spam e baixa qualidade | classificador de qualidade | talvez | não verificado | Comece com heurísticas como domínio, razão texto/HTML e duplicatas. |

### 5.3 Rodar em Rust localmente ☑️

- **fastembed-rs** (Apache-2.0):
  - embeddings e rerank (`TextRerank::try_new(...).rerank(query, docs, ...)`) sobre `ort` e `tokenizers`;
  - uso **síncrono, sem Tokio**, o que se encaixa num executor de efeitos via `spawn_blocking`;
  - baixa o modelo no primeiro uso, guarda em cache e aceita modelo local, então funciona offline.
- **Latência** (benchmark Qdrant de 25/09/2026, M4 Max, CPU). *(rev.)* O lado Rust medido é o crate
  **`cross-encode-rs`** da Qdrant, **não o fastembed-rs**, que não foi testado. O "fastembed" do benchmark é o
  **Python**.
  - MiniLM-L-6 p99: 36 ms (cross-encode-rs), contra 49 ms (fastembed Python) e 51 ms (sentence-transformers).
  - jina-reranker-v2-multilingual p50: 131 ms, contra 189 e 191 ms.
  - Todos chamam o mesmo ONNX Runtime, então **o runtime importa mais que a linguagem**.
  - Criar a sessão leva 33,5 ms (fastembed Python) e 37,6 ms (cross-encode-rs).
  - No macOS, fixe o **CPU Execution Provider**. Com o CoreML, que o sentence-transformers via Optimum usou por
    padrão, o MiniLM teve p50 de 213 ms, contra 29 ms no CPU EP.
- **Prompt Guard 86M (export ONNX comunitário):**
  - limite de 512 tokens, então páginas precisam ser fatiadas;
  - **1,12 GB em fp32** sem quantização, com tokenizer de 16,3 MB e vocabulário de 251 mil tokens;
  - o repositório não tem *model card* nem manutenção.
  - *(rev.)* O card original da Meta usa a **Llama 3.1 Community License**. O total é de cerca de 279M parâmetros
    (86M de backbone e 192M de embeddings, base mDeBERTa-v3).
  - O sucessor, **Llama Prompt Guard 2** (86M/22M), usa a Llama 4 Community License e é **binário**
    (benign/malicious). O 22M é o candidato natural para embutir.
  - 💭 Quantize para INT8 ou avalie um DeBERTa-small antes de embutir no binário.

### 5.4 Classificador aumenta o determinismo?

Sim, com ressalvas.

- **Com pesos fixos, mesmo runtime, CPU EP e lote fixo, a inferência é repetível na prática.** É muito mais
  estável que uma LLM.
- ☑️ Mas **modelos quantizados dinamicamente**, como o BGE-M3Q no fastembed, **mudam os vetores conforme a
  composição do lote**. Para ranking determinístico, use modelos não quantizados ou lote fixo.
- Não houve verificação sobre igualdade bit a bit entre hardwares e versões do ONNX Runtime.
- 💭 **A solução é a mesma da LLM:** o classificador é um **efeito gravado** (`Classified{scores, model}`, com
  fingerprint de modelo e runtime). O replay usa os scores gravados, e os limiares ficam no redutor. Assim o
  determinismo do *processo* não depende do determinismo numérico do modelo.

---

## 6. Recomendações concretas, em ordem

1. **ADR-008: núcleo de pesquisa event-sourced**, depois da ADR-007 da migração. Ela define:
   - redutor puro + efeitos;
   - log de eventos em SQLite, nas tabelas `research_sessions` e `research_events`;
   - `CallId` determinístico;
   - replay como teste de regressão obrigatório.
2. **Spike de 1 a 2 dias:** FSM à mão com `Planning→Searching→Dedup→Ranking→Assessing→Synthesizing→Verifying`.
   Um provedor de busca, `LlmPort` com `Replay` e `Ollama`, e um snapshot `insta` do relatório reproduzido a
   partir do log.
3. **Fase 1 do produto, modo B:** tools MCP `research_start`, `research_next`, `research_submit`,
   `research_status` e `research_result`, mais um *prompt* MCP de síntese. Cada resposta com menos de 50.000
   caracteres, sem sampling e sem Tasks.
4. **Reranker local (fastembed-rs, `bge-reranker-v2-m3` ou jina-v2-multilingual por causa do PT-BR)** no
   `Ranking`. Mede-se com um conjunto de pares (query, fonte) rotulados.
5. **Detector de injection** no `Screening`, depois de medir tamanho e latência quantizados. Enquanto isso,
   marcar o conteúdo web como *untrusted* no evidence pack.
6. **Fase 2, modo A1 (BYOK)** sobre o mesmo núcleo: chaves no keychain; provedores OpenAI-compatible, Anthropic
   API e Ollama. **Nunca** oferecer "login com Claude Pro/Max". Avaliar *Sign in with ChatGPT* só se o projeto
   for open source ou parceiro aprovado.
7. **Roteador estilo Jev (Laya)**: só se o A1 mostrar custo de BYOK relevante. Antes disso, regra simples.
8. **A2 (assinatura do app):** fora do escopo até haver backend, billing e um modelo de margem.

## 7. Cruzamento com `Implementação do LDR em Rust.md`

| Tema | Documento anterior | Esta pesquisa |
|---|---|---|
| Padrão do núcleo | *sans-IO*, FSM pura e portas LLM tipadas | **Concorda.** Mesmo princípio, com precedentes verificados (Duroxide, statig, VCR do assay-core). |
| Assinatura Claude em app de terceiros | inviável | **Concorda** ✅ |
| *Sign in with ChatGPT* | exceção oficial, exige aprovação | **Concorda** ☑️ |
| MCP Sampling | descontinuado pela SEP-2577 e sem suporte no Claude Code | **Confirmado** ✅ *(rev.)*: revisão 2026-07-28, janela de 12 meses (SEP-2596), Claude Code sem suporte (issue #1785 aberta) |
| Ferramenta para harness como ponto de partida | melhor custo-risco, "desde que evite o padrão ingênuo" | **Concorda.** Aqui o padrão não ingênuo é a FSM suspensa em `CallLlm` com `research_next`/`research_submit`. |
| Margens de plano fixo (−64% a −423%) | simulação própria | *(rev.)* **Sem fonte.** A nota 24 é um placeholder (`docs.google.com/unknown_url`), e há incoerências internas. Ver a validação. |
| Classificador / Jev | **não aborda** | §5 deste documento |

## 8. Lacunas e perguntas abertas

- ~~Seed e temperature por provedor~~: *(rev.)* respondido na §3.4. Nenhum provedor garante determinismo.
- Crates de cliente LLM e agentes: só o `genai` foi confirmado (0.7.7). `rig`, `async-openai`, `swiftide` e
  `langchain-rust` não foram verificados. Decidir num spike.
- Suporte a Tasks e sampling: *(rev.)* o Claude Code tem Tasks e não tem sampling. Claude Desktop (chat) e Cursor
  não puderam ser verificados.
- Termos do OpenRouter para revenda: não verificados. Os do Google foram verificados (§4.2).
- Acurácia de reranker e NLI em português: medir com um conjunto próprio.
- ~~Licença do Prompt Guard e do Nimble~~: *(rev.)* respondido na §5.
- Mecânica real do loop das estratégias do LDR: ler o código, porque o doc está defasado e as descrições foram
  refutadas.

## 9. Fontes

**Primárias**
- LDR: [architecture.md](https://github.com/LearningCircuit/local-deep-research/blob/main/docs/architecture.md) ·
  [architecture/OVERVIEW.md](https://github.com/LearningCircuit/local-deep-research/blob/main/docs/architecture/OVERVIEW.md) ·
  [README e código](https://github.com/LearningCircuit/local-deep-research) (`web_search_engines/search_engine_base.py`)
- statig: [docs.rs](https://docs.rs/statig/latest/statig/) · [lib.rs](https://docs.rs/crate/statig/latest/source/src/lib.rs)
- Duroxide: [docs.rs](https://docs.rs/crate/duroxide/latest) · [GitHub](https://github.com/microsoft/duroxide)
- juncture: [docs.rs](https://docs.rs/crate/juncture/0.1.0) · [GitHub](https://github.com/greatwallisme/juncture)
- assay-core VCR: [vcr/mod.rs](https://docs.rs/crate/assay-core/3.9.1/source/src/vcr/mod.rs)
- Claude Code, limites MCP: [code.claude.com/docs/en/mcp](https://code.claude.com/docs/en/mcp)
- Anthropic, compliance: [legal-and-compliance](https://code.claude.com/docs/en/legal-and-compliance.md)
- OpenAI, Sign in with ChatGPT: [help.openai.com/articles/20001542](https://help.openai.com/articles/20001542)
- MCP: [extensions overview](https://modelcontextprotocol.io/extensions/overview.md) ·
  [client matrix](https://modelcontextprotocol.io/extensions/client-matrix.md) ·
  [SEP-2577](https://modelcontextprotocol.io/seps/2577-deprecate-roots-sampling-and-logging)
- VS Code, sampling: [blog 2025-06-12](https://code.visualstudio.com/blogs/2025/06/12/full-mcp-spec-support) ·
  [v1.101](https://code.visualstudio.com/updates/v1_101)
- MCP deep research "puro": [reading-plus-ai/mcp-server-deep-research](https://github.com/reading-plus-ai/mcp-server-deep-research)
- LiteLLM decision classifiers (Jev/Laya/Nimble): [docs](https://docs.litellm.ai/docs/auto_router/decision_classifiers) ·
  [Nimble](https://github.com/bespokelabsai/nimble) · [Laya](https://github.com/NandhaKishorM/laya)
- fastembed-rs: [docs.rs](https://docs.rs/crate/fastembed/latest/)

**Secundárias**
- [The Register, 2026-02-20: Anthropic clarifica a proibição](https://www.theregister.com/2026/02/20/anthropic_clarifies_ban_third_party_claude_access)
- [Docker: gravação de sessões no cagent](https://www.docker.com/blog/deterministic-ai-testing-with-session-recording-in-cagent/)
- [Qdrant: oxidizing cross-encoders](https://qdrant.tech/blog/oxidizing-cross-encoders/)
- [Prompt-Guard-86M ONNX (export comunitário)](https://huggingface.co/prompt-security/Prompt-Guard-86M_onnx)
- [claude-code issue #1785](https://github.com/anthropics/claude-code/issues/1785) (fórum)
