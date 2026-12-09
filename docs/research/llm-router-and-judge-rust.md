# LLM Router e LLM Judge em Rust para o Chieko

> **Data:** 2026-12-09
> **Método:** inspeção do repositório + documentação oficial, repositórios upstream, especificações e
> artigos primários.
> **Escopo:** padrões de roteamento e avaliação, opções Rust, portabilidade e plano específico para o Chieko.

## Como ler

`☑️` indica fato extraído de uma fonte primária; `💭` indica recomendação ou inferência de design. As fontes
externas são links diretos para a documentação, código ou publicação que sustenta a afirmação. Os fatos sobre
o próprio Chieko apontam para os arquivos do repositório.

## 1. Resposta executiva

☑️ O Chieko hoje é um workspace `uv` de Python 3.13, organizado em `core`, `knowledge-base`, `research-engine`,
`article-generator`, `knowledge-graph`, cinco servidores MCP e aplicações CLI/Web; a arquitetura declara
MCP-native, local-first, Markdown-first, SQLite/FTS5 e vendor agnostic ([`ARCHITECTURE.md`](../../ARCHITECTURE.md),
[`pyproject.toml`](../../pyproject.toml)).

☑️ O contrato que a migração para Rust precisa preservar é principalmente de dados e protocolo: Markdown com
frontmatter, SQLite e JSON-RPC/MCP; o plano local propõe `chieko-core`, `chieko-store`, `chieko-research`,
`chieko-mcp-common` e binários MCP separados ([handoff-10](../rust-migration/handoff-10-migration-plan.md),
[ADR-004](../adr/ADR-004-mcp-transport-and-agent-interoperability.md)).

💭 **Recomendação:** adotar primeiro um `RouterCore` determinístico e embutido no crate de pesquisa, com política
de regras, cascata por threshold, limites de custo/latência e fallback explícito. O roteador deve devolver uma
decisão tipada e auditável; não deve decidir o fluxo de pesquisa nem permitir que uma resposta textual livre da
LLM escolha uma transição.

💭 **Recomendação para judge:** começar com avaliações pointwise baseadas em rubric/criteria, saída estruturada e
um conjunto pequeno de casos anotados por humanos. Usar pairwise apenas para comparar modelos/prompts em offline;
usar reference-based e verificadores programáticos para fatos, citações, JSON e invariantes. A saída do judge deve
ser um registro de avaliação, nunca a única autoridade para publicar uma nota ou alterar o estado da pesquisa.

💭 **Sequência proposta:**

1. **Fase 0 — contrato e corpus:** definir `LlmRequest`, `RouteDecision`, `JudgeVerdict`, schemas JSON e um corpus
   dourado de prompts, respostas e decisões; validar a paridade Python/Rust.
2. **Fase 1 — router determinístico:** regras, prioridades, custo, latência, retries, cooldowns e fallbacks;
   registrar modelo escolhido, política, razão, custo previsto e resultado.
3. **Fase 2 — semantic routing controlado:** embedding/classificador local para escolher classe ou tier; fallback
   sempre para regra segura; calibrar threshold no corpus do Chieko.
4. **Fase 3 — judge offline:** rubric pointwise, reference-based e checagens programáticas; calibração contra
   amostras humanas, permutação de ordem para pairwise e métricas de consistência.
5. **Fase 4 — aprendizado opcional:** bandit/cost-aware somente quando houver tráfego e feedback suficientes;
   começar como experimento separado, com limite de risco e rollback.

## 2. O que foi encontrado no Chieko

| Aspecto | Evidência local | Implicação |
|---|---|---|
| Linguagem e empacotamento | Python `>=3.13`, workspace `uv`, Pydantic v2, `aiosqlite`, `httpx`, FastAPI, `mcp` ([workspace](../../pyproject.toml), [dependências](../../packages/core/pyproject.toml), [research-engine](../../packages/research-engine/pyproject.toml)) | O primeiro router/judge pode coexistir com Python, mas a API deve ser agnóstica de provedor e preparada para Rust. |
| Núcleo de domínio | `models.py` contém `Source`, `ResearchSession`, `KnowledgeItem`, `Article` e demais modelos Pydantic ([models.py](../../packages/core/chieko_core/models.py)); `interfaces.py` contém ABCs de knowledge base, pesquisa e artigos ([interfaces.py](../../packages/core/chieko_core/interfaces.py)) | `RouteDecision` e `JudgeVerdict` devem ser modelos de domínio novos no futuro crate core, não tipos vazando de um SDK de LLM. |
| Pesquisa | `ResearchSessionManager` persiste sessões em SQLite; `SourceCollector` baixa HTML; `CitationTracker` registra fontes; `ReportGenerator` gera Markdown ([session.py](../../packages/research-engine/chieko_research_engine/session.py), [collector.py](../../packages/research-engine/chieko_research_engine/collector.py), [citations.py](../../packages/research-engine/chieko_research_engine/citations.py), [reporter.py](../../packages/research-engine/chieko_research_engine/reporter.py)) | O router deve ser chamado numa fronteira de modelo, com contexto de tarefa e orçamento; o judge deve avaliar relatório/citações com acesso explícito às fontes. |
| MCP | O servidor de pesquisa expõe `create_research_session`, `add_research_note`, `collect_source` e `generate_research_report` em stdio ([server.py](../../mcp/research-server/chieko_research_server/server.py)); o MCP usa JSON-RPC e define stdio e Streamable HTTP como transportes ([especificação MCP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)) | O caminho local deve continuar stdio; a camada Rust precisa manter stdout exclusivamente como canal MCP e logs em stderr. |
| Migração | O plano propõe Fase 0 com golden corpus, Fase 2 para `research`, Fase 3 para servidores MCP e corte gradual ([handoff-10](../rust-migration/handoff-10-migration-plan.md)) | Router e judge devem ser introduzidos como crates/adaptadores pequenos e testados antes do corte de servidores. |

## 3. Padrões de LLM Router

### 3.1 Comparação dos padrões

| Padrão | Decisão | Evidência upstream | Adequação ao Chieko |
|---|---|---|---|
| **Modelo único / regras** | Sempre usar um modelo, ou selecionar por regras determinísticas de domínio, privacidade, modalidade, tamanho e orçamento. | LiteLLM separa filtros de candidatos da estratégia de seleção; seu `simple-shuffle` pode escolher por peso, e a documentação do vLLM Semantic Router descreve sinais heurísticos executados em código ([LiteLLM strategies](https://docs.litellm.ai/docs/router/learn/strategies), [vLLM lifecycle](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md)). | **Primeira etapa recomendada.** É explicável, testável sem LLM e compatível com o local-first. |
| **Cascata / threshold** | Começar com modelo barato/rápido; escalar quando a dificuldade, risco ou confiança cair abaixo/acima do limiar. | RouteLLM usa um router para escolher entre modelo forte e fraco e associa cada pedido a um `cost threshold`; recomenda calibrar o threshold no tipo de consulta real ([RouteLLM README](https://github.com/lm-sys/RouteLLM), [calibration code/docs](https://github.com/lm-sys/RouteLLM/blob/main/routellm/calibrate_threshold.py)). | **Muito adequado** para “resumo rápido → pesquisa detalhada” e “modelo local → provedor”, desde que o threshold seja medido e versionado. |
| **Mixture-of-models / colaboração limitada** | Selecionar ou combinar modelos; exemplos incluem fan-out, segunda opinião, quorum e síntese, com limite de chamadas. | vLLM Semantic Router modela uma decisão que pode selecionar um modelo ou executar estratégia multi-modelo limitada ([overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md)); o repositório descreve “select or combine models” e recipes ([intro](https://github.com/vllm-project/semantic-router/blob/main/website/docs/intro.md)). | **Adiar.** O custo, a latência e a complexidade de reconciliar citações crescem rápido; usar depois para verificação de alto risco. |
| **Semantic routing** | Classificar intenção/dificuldade/risco por embeddings, classificador ou decision model e mapear a classe para uma rota. | vLLM Semantic Router define `Signal`, `Projection`, `Decision` e `Algorithm`; sinais heurísticos rodam em código e sinais julgados por modelo retornam respostas tipadas ([objetos e lifecycle](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md)); seu código separa o router em Go e runtime/modelos em outros processos ([contributing](https://github.com/vllm-project/semantic-router/blob/main/CONTRIBUTING.md), [design](https://github.com/vllm-project/semantic-router/blob/main/src/model-runtime/docs/design.md)). | **Segunda etapa.** Um classificador local de baixo custo pode escolher `quick`, `deep`, `code`, `privacy` ou `citation_check`, mas uma regra segura deve cobrir falha, desconhecido e drift. |
| **Cost-aware / latency-aware** | Escolher o candidato que satisfaz restrições de custo, uso, latência e capacidade, em vez de apenas uma classe semântica. | LiteLLM documenta `latency-based-routing`, `cost-based-routing`, `usage-based-routing`, pesos, limites e contadores ([strategies](https://docs.litellm.ai/docs/router/learn/strategies), [configuration](https://docs.litellm.ai/docs/router/api_reference/configuration)). | **Adequado após instrumentação.** Exige preço/versionamento, contagem de tokens, p50/p95 e uma política de orçamento por sessão. |
| **Bandit / experimentação adaptativa** | Tratar modelos/prompts como braços; explorar e explorar com feedback, em vez de fixar pesos. | TensorZero documenta Track-and-Stop para identificação do melhor braço, alocação adaptativa, GLRT e limites `epsilon`/`delta`; a implementação publicada era em Rust ([bandits no gateway](https://www.tensorzero.com/blog/bandits-in-your-llm-gateway/)). | **Não usar no caminho crítico inicial.** Sem feedback de qualidade e volume, o algoritmo aprende ruído; usar primeiro em experimento offline ou tráfego explicitamente opt-in. |
| **Fallback / retry / cooldown** | Repetir no mesmo grupo, excluir deployment doente, mudar de grupo ou usar rota de emergência conforme tipo de erro. | LiteLLM diferencia retry, fallback e cooldown, suporta políticas por classe de erro e limita profundidade de fallback ([reliability](https://docs.litellm.ai/docs/router/learn/reliability)); weighted failover tenta pares saudáveis antes de cruzar para outro grupo ([routing](https://docs.litellm.ai/docs/routing)). | **Obrigatório desde a Fase 1.** É mais importante para disponibilidade do Chieko do que um classificador sofisticado. |

### 3.2 Detalhes operacionais e riscos

#### Regras e seleção única

☑️ Uma estratégia pode ser completamente determinística: LiteLLM registra que `simple-shuffle` não precisa de
estado, enquanto outras estratégias usam contadores e amostras de latência/uso ([estratégias](https://docs.litellm.ai/docs/router/learn/strategies)).

💭 Para o Chieko, a política mínima deve avaliar nesta ordem: (a) restrições de privacidade/localidade; (b) tipo de
tarefa; (c) contexto e capacidade do modelo; (d) orçamento restante; (e) saúde do provedor; (f) desempate estável.
Essa ordem é uma recomendação de design, não uma propriedade de LiteLLM.

#### Cascata e threshold

☑️ RouteLLM expõe o threshold no campo `model` do servidor compatível com OpenAI, e documenta que thresholds
dependem do tipo de router e das consultas recebidas; calibrar em dataset diferente pode alterar a fração real de
chamadas ao modelo forte ([servidor e threshold](https://github.com/lm-sys/RouteLLM#server), [calibration](https://github.com/lm-sys/RouteLLM#threshold-calibration)).

💭 O Chieko deve armazenar `policy_version`, `threshold`, `route_score`, `candidate_set` e `selected_model` junto
à sessão. O fallback de um threshold não deve chamar o judge em loop indefinido: o número máximo de hops deve estar
no estado da sessão e no orçamento.

#### Mixture-of-models

☑️ O vLLM Semantic Router separa o loop do agente — ferramentas, estado e execução permanecem no harness — da
seleção/coordenação de modelos no router ([overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md)).

💭 Essa separação é especialmente importante no Chieko: fan-out de pesquisa não deve ser confundido com fan-out de
LLM. O primeiro pode paralelizar coleta de fontes; o segundo requer uma regra explícita para consenso, desempate,
deduplicação de citações e custo máximo.

#### Semantic routing

☑️ O vLLM Semantic Router aceita requests Chat Completions, Responses e Anthropic Messages e devolve metadados de
rota; sua configuração canônica é YAML e o router pode ser standalone ou integrado como Envoy ExtProc
([lifecycle e protocolos](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md), [API](https://github.com/vllm-project/semantic-router/blob/main/website/docs/api/router.md)).

☑️ O upstream descreve o router como **Go puro** no caminho principal; Rust aparece em bindings/runtime históricos ou
auxiliares, não como implementação do router ([design e inventário](https://github.com/vllm-project/semantic-router/blob/main/src/model-runtime/docs/design.md), [contribuição](https://github.com/vllm-project/semantic-router/blob/main/CONTRIBUTING.md)).

💭 Para Rust, portar somente o contrato de sinais/decisões, não a implementação inteira: `enum Signal`, scores
normalizados, `DecisionRule`, `CandidatePool` e um `RouterTrace` serializável. Isso mantém o semantic router
substituível por regras, classificador ONNX, embedding local ou endpoint remoto.

#### Bandit e custo

☑️ O artigo técnico do TensorZero descreve bandit como uma escolha entre **identificação do melhor braço** e
**minimização de regret**, e explica que Track-and-Stop aloca amostras adaptativamente e usa teste de razão de
verossimilhança generalizado com controle de erro anytime ([TensorZero](https://www.tensorzero.com/blog/bandits-in-your-llm-gateway/)).

☑️ A mesma fonte explicita desafios de produção — feedback atrasado, requests concorrentes, custo de recalcular
probabilidades e throughput variável — e afirma que sua implementação usa Rust, atualização periódica e Clarabel
para a otimização ([desafios e implementação](https://www.tensorzero.com/blog/bandits-in-your-llm-gateway/)).

⚠️ O site do TensorZero informa que o projeto não é mais mantido, e o repositório GitHub está arquivado; portanto,
essa implementação deve ser tratada como referência algorítmica, não como dependência de produção
([aviso do projeto](https://www.tensorzero.com/), [repositório arquivado](https://github.com/tensorzero/tensorzero)).

💭 O Chieko deve começar com um score de custo previsível, por exemplo `quality_guardrail - λ·estimated_cost - μ·latency`,
mas só ativar aprendizado depois de possuir feedback rotulado, limites de gasto e uma rota fixa de rollback. Essa
fórmula é uma proposta, não uma API upstream.

#### Fallback e resiliência

☑️ A documentação do LiteLLM separa: retry repete no mesmo grupo, fallback muda de grupo, e cooldown remove um
deployment de todas as escolhas por um período; também recomenda que o router seja o único loop de retry, evitando
retries duplicados no SDK do provedor ([reliability](https://docs.litellm.ai/docs/router/learn/reliability)).

☑️ O vLLM Semantic Router descreve fallback quando nenhuma decisão casa e fail-open para sinais atrasados ou
falhos, deixando o selector usar uma rota padrão ([overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md), [design](https://github.com/vllm-project/semantic-router/blob/main/src/model-runtime/docs/design.md)).

💭 A política do Chieko deve distinguir erros retryable (timeout, 429, 5xx), erros de contrato (JSON inválido), erros
de segurança/política e erros de contexto. Um fallback de modelo não deve mascarar erro de schema sem registrar o
motivo, e nunca deve trocar para provedor cloud quando a regra de privacidade exige local.

## 4. Padrões de LLM Judge

### 4.1 Tipos de avaliação

| Padrão | Entrada | Saída típica | Quando usar no Chieko | Fonte primária |
|---|---|---|---|---|
| **Pointwise** | Uma resposta e uma pergunta/contexto | nota, label, booleano e justificativa | qualidade de relatório, relevância, clareza, completude | FastChat recomenda single-answer grading no MT-Bench e calcula nota por turn ([README](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md)); OpenAI Evals descreve model-graded eval que envolve a resposta numa prompt de avaliação ([templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md)). |
| **Pairwise** | Mesma pergunta e duas respostas anonimizadas | A, B ou empate; eventualmente notas por candidato | comparar dois modelos/prompts no corpus offline | FastChat implementa `pairwise-baseline` e `pairwise-all`, e executa também a ordem invertida ([README](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md), [common.py](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/common.py)); o artigo MT-Bench documenta vieses de posição, verbosidade e auto-preferência ([paper](https://arxiv.org/abs/2306.05685)). |
| **Reference-based** | Pergunta, resposta candidata e referência/ground truth | factualidade, cobertura, entailment ou erro | verificar fatos, citações, JSON esperado e campos obrigatórios | OpenAI Evals possui um template `fact` que compara submission com expert ([fact.yaml](https://github.com/openai/evals/blob/main/evals/registry/modelgraded/fact.yaml)); G-Eval contrasta métricas reference-based com avaliadores reference-free e reporta o desenho experimental ([paper](https://arxiv.org/abs/2303.16634)). |
| **Reference-free** | Pergunta, resposta e rubric, sem resposta ideal | score de qualidade ou critério | estilo, utilidade e casos abertos em que não existe resposta única | G-Eval propõe avaliar com LLM e form-filling sem referência em tarefas abertas ([paper](https://arxiv.org/abs/2303.16634)); OpenAI Evals descreve o uso quando a resposta pode variar bastante ([templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md)). |
| **Rubric / criteria** | Critérios explícitos, escala e exemplos, além da resposta | scores por critério + justificativa estruturada | decompor “qualidade” em factualidade, cobertura, citações, segurança e estilo | OpenAI Evals define `criteria-checking` e recomenda rubric exaustiva ou resposta de referência ([templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md), [build-eval](https://github.com/openai/evals/blob/main/docs/build-eval.md)); Langfuse documenta scores numéricos, categóricos e booleanos ([LLM-as-a-judge](https://langfuse.com/docs/evaluation/evaluation-methods/llm-as-a-judge)). |
| **Programmatic / hybrid** | Saída, schema, fontes e invariantes | aprovado/reprovado ou score calculado | citações resolvíveis, JSON, URLs, orçamento e ausência de PII | OpenAI Evals orienta escolher lógica customizada quando o critério é determinístico ([templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md)); Langfuse separa code evaluators de LLM-as-a-judge ([core concepts](https://langfuse.com/docs/evaluation/core-concepts)). |

### 4.2 Calibração, viés e métricas

☑️ O artigo de MT-Bench relata que judges fortes podem aproximar preferências humanas em tarefas abertas, mas
documenta limitações de posição, verbosidade, auto-preferência e raciocínio; a conclusão não autoriza tratar um
score de LLM como verdade observada ([MT-Bench](https://arxiv.org/abs/2306.05685)).

☑️ FastChat grava os dois sentidos de um pairwise (`A/B` e `B/A`) e normaliza os nomes antes de agregar o resultado
([common.py](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/common.py)); esse é um mecanismo concreto
para detectar ou reduzir viés de posição.

☑️ O G-Eval reporta Spearman 0,514 entre seu score com GPT-4 e humanos em sumarização no experimento apresentado,
e também chama atenção para viés em favor de textos gerados por LLM ([abstract](https://arxiv.org/abs/2303.16634)).

☑️ Langfuse recomenda calibrar o judge contra exemplos rotulados e comparar os scores com anotações humanas; o
mesmo sistema suporta scores numéricos, categóricos e booleanos ([LLM-as-a-judge](https://langfuse.com/docs/evaluation/evaluation-methods/llm-as-a-judge), [score types](https://langfuse.com/docs/evaluation/core-concepts)).

💭 **Protocolo de calibração recomendado para o Chieko:**

1. Fixar versão da rubric, prompt, modelo judge, temperatura/parâmetros efetivamente enviados e schema de saída.
2. Criar um conjunto estratificado de casos com pelo menos duas anotações humanas por critério; manter casos de
   fronteira e casos adversariais.
3. Para pointwise, reportar correlação de score com humanos, erro absoluto por critério, taxa de aprovação e
   consistência em repetição; para labels, reportar matriz de confusão, macro-F1 e concordância corrigida por acaso.
4. Para pairwise, balancear A/B, repetir com ordem invertida e reportar win-rate, empates, taxa de reversão e
   intervalo de incerteza; usar Elo/Bradley-Terry somente para ranking exploratório.
5. Medir custo, latência e taxa de erro do judge separadamente; um judge que falha ou produz schema inválido não
   deve ser convertido silenciosamente em nota zero.

Os itens acima são critérios de engenharia propostos; as fontes que motivam o protocolo são o procedimento
pairwise do FastChat, os vieses observados no MT-Bench, a calibração recomendada pelo Langfuse e o uso de
correlação com humanos no G-Eval ([FastChat](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md),
[MT-Bench](https://arxiv.org/abs/2306.05685), [Langfuse](https://langfuse.com/docs/evaluation/evaluation-methods/llm-as-a-judge),
[G-Eval](https://arxiv.org/abs/2303.16634)).

☑️ Para rankings pairwise, o próprio FastChat mantém implementações de Elo e Bradley–Terry, bootstrap e intervalos
para o leaderboard ([rating systems](https://github.com/lm-sys/FastChat/blob/main/fastchat/serve/monitor/rating_systems.py),
[Elo/BT analysis](https://github.com/lm-sys/FastChat/blob/main/fastchat/serve/monitor/elo_analysis.py)).

💭 Para o relatório do Chieko, o score principal deve ser multidimensional, por exemplo:

```text
JudgeVerdict {
  factuality: 0..1,
  source_grounding: 0..1,
  citation_completeness: 0..1,
  task_completion: 0..1,
  safety: pass/fail,
  overall: 0..1,
  rationale: string,
  evidence: [source_id | span | check_id],
  judge_model: string,
  rubric_version: string,
}
```

Isso é uma proposta de contrato; a decisão de aprovação deve ser uma função determinística dos campos e dos
limites, não uma string como `"looks good"`.

## 5. Implementações Rust e maturidade

| Projeto | Linguagem/superfície | O que oferece | Maturidade útil para Chieko | Decisão |
|---|---|---|---|---|
| **`rig` / `rig-evals`** | Rust | `rig-evals` modela `Dataset`, `Experiment`, `Target`, `Evaluator`, `LlmJudge`, repetições, thresholds e saídas JSON/JUnit/Markdown ([docs do crate](https://docs.rs/rig-evals/latest/rig_evals/)); o projeto publica releases e mantém corpus de cassettes/replay ([release v0.44](https://github.com/0xPlaygrounds/rig/releases/tag/v0.44.0), [test doctrine](https://github.com/0xPlaygrounds/rig/blob/main/tests/README.md)). | **A opção Rust mais próxima de judge experimental pronto.** Ainda é uma dependência de framework, não o contrato do Chieko; congelar versão e testar o schema. | Usar como referência ou adaptador opcional na Fase 3; não fazer `ResearchSession` depender de tipos Rig. |
| **`async-openai`** | Rust | Cliente não oficial baseado na especificação OpenAPI, streaming SSE, retries e compatibilidade com endpoints OpenAI; Cargo features incluem `evals` e `grader` ([README upstream](https://github.com/64bit/async-openai), [Cargo.toml](https://github.com/64bit/async-openai/blob/main/async-openai/Cargo.toml)). | **Cliente maduro, não router/judge.** A superfície acompanha a API e pode mudar; não abstrai Anthropic nem política de pesquisa. | Usar atrás de `LlmProvider`, com `serde`/tipos próprios e testes de wire. |
| **`rmcp`** | Rust oficial do MCP | SDK oficial com runtime Tokio, tools/macros, stdio, Streamable HTTP e features de autenticação ([README upstream](https://github.com/modelcontextprotocol/rust-sdk), [roadmap](https://github.com/modelcontextprotocol/rust-sdk/blob/main/ROADMAP.md)). | **Candidato natural para a migração MCP.** O upstream acompanha revisões do protocolo, mas o próprio roadmap e issues justificam pinagem, testes com clientes e spike local ([issues](https://github.com/modelcontextprotocol/rust-sdk/issues)). | Adotar no crate `mcp-common` após validar `tools/list`, `tools/call`, erros, stdout e compatibilidade com clientes. |
| **LiteLLM Rust core** | Rust dentro do upstream LiteLLM | A documentação atual descreve `litellm-router-core` como núcleo que decide retries, fallbacks, seleção e estado; o workspace Rust está no repositório principal ([core/host](https://docs.litellm.ai/docs/router/learn/core_and_hosts), [workspace Cargo](https://github.com/BerriAI/litellm/blob/main/litellm-rust/Cargo.toml)). | **Gateway-grade, mas acoplado ao produto LiteLLM e em migração.** Não presumir API pública estável de crate; acompanhar release/commit. | Avaliar como processo externo ou referência de políticas; não embutir sem contrato/licença/versionamento explícitos. |
| **vLLM Semantic Router** | Router principal em Go; CLI/runtime e componentes auxiliares separados | YAML de recipes, sinais, decisões, seleção/coordenação, OpenAI/Anthropic-compatible e Envoy ExtProc ([overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md), [contribuição](https://github.com/vllm-project/semantic-router/blob/main/CONTRIBUTING.md)). | **Referência forte de arquitetura semântica**, não biblioteca Rust. Há superfície operacional (Docker/Kubernetes/Envoy) muito maior que o Chieko local. | Portar apenas conceitos/protocolo; não adotar todo o stack. |
| **RouteLLM** | Python | Routers `mf`, `bert`, `sw_ranking`, servidor compatível com OpenAI, avaliação em benchmarks e calibração de thresholds ([README](https://github.com/lm-sys/RouteLLM), [pyproject](https://github.com/lm-sys/RouteLLM/blob/main/pyproject.toml)). | **Boa referência científica/operacional para cascata**, mas dependências PyTorch/Transformers/Pandas e ausência de crate Rust tornam o porte substancial. | Reproduzir o contrato de threshold; não portar o modelo antes de provar ganho com corpus Chieko. |
| **TensorZero** | Rust/LLM gateway | Gateway, evals, judges, experimentação e bandits aparecem no upstream ([README](https://github.com/tensorzero/tensorzero)). | **Não é candidato de produção:** o projeto informa que não é mais mantido e o repositório está arquivado ([site](https://www.tensorzero.com/), [repo](https://github.com/tensorzero/tensorzero)). | Usar somente como leitura de desenho de eval/bandit. |
| **OpenAI Evals / FastChat judge** | Python | Templates criteria/fact/model-graded e execução pointwise/pairwise ([OpenAI Evals templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md), [FastChat judge](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md)). | **Maduros como referências upstream**, mas não Rust. O risco está em reproduzir prompt, parser e agregação, não em chamar a API. | Manter corpus/prompts agnósticos e implementar executor Rust próprio; comparar contra Python durante a migração. |

### Conclusão de maturidade

☑️ Há peças Rust utilizáveis para transporte, cliente, experimentos e MCP (`rmcp`, `async-openai`, `rig-evals`),
mas as referências de router/judge mais completas continuam distribuídas entre Python, Go e serviços gateway
([RouteLLM](https://github.com/lm-sys/RouteLLM), [vLLM Semantic Router](https://github.com/vllm-project/semantic-router),
[OpenAI Evals](https://github.com/openai/evals), [FastChat](https://github.com/lm-sys/FastChat)).

💭 A maturidade suficiente para o Chieko é construir uma camada pequena própria e usar essas bibliotecas por trás
de traits. Isso reduz o risco de o formato do vault, a sessão SQLite ou o protocolo MCP ficarem acoplados a uma
framework de agentes em rápida evolução.

## 6. Como portar para Rust

### 6.1 Contrato comum recomendado

💭 Definir no `chieko-core` um contrato de efeito, sem importar SDK de provedor:

```rust
pub struct LlmRequest {
    pub provider: ProviderId,
    pub model: ModelId,
    pub messages: Vec<Message>,
    pub response_schema: Option<JsonSchema>,
    pub max_tokens: Option<u32>,
    pub timeout: Duration,
}

pub trait LlmProvider {
    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError>;
}

pub struct RouteContext {
    pub task: TaskKind,
    pub privacy: PrivacyClass,
    pub estimated_input_tokens: u32,
    pub budget_remaining: Money,
    pub candidates: Vec<ModelCandidate>,
}

pub trait RouterPolicy {
    fn decide(&self, context: &RouteContext) -> Result<RouteDecision, RouteError>;
}

pub trait Judge {
    async fn evaluate(&self, case: JudgeCase) -> Result<JudgeVerdict, JudgeError>;
}
```

💭 A implementação concreta deve registrar request efetivo, resposta, erro, retry, fallback, custo, latência,
modelo judge/router e versões de policy/rubric. O log permite replay do resultado gravado; não se deve prometer
determinismo de uma API externa só porque a temperatura foi configurada para zero.

### 6.2 Python → Rust

☑️ O Chieko usa Pydantic v2 para modelos e validação; o handoff de migração alerta que `serde` é mais estrito que
Pydantic e que coerções de UUID/data vindas de YAML/JSON precisam ser tratadas caso a caso ([handoff core](../rust-migration/handoff-02-core.md), [Pydantic dependency](../../packages/core/pyproject.toml)).

💭 Riscos concretos do porte de router/judge Python:

- **Coerção e defaults:** reproduzir `default_factory`, valores ausentes, enums snake_case e `dict[str, Any]` com
  `serde(default)`, `serde_json::Value` e validação explícita.
- **Concorrência:** substituir `asyncio`/`aiosqlite` por Tokio e uma camada de store; não compartilhar conexões nem
  contadores de retry sem definir sincronização e escopo.
- **Parsing de judge:** eliminar regex permissiva como contrato; exigir JSON Schema, validar limites e preservar a
  resposta bruta para auditoria.
- **Reprodução:** criar cassettes/golden corpus na fronteira `LlmProvider`; o handoff local já exige golden corpus e
  paridade antes da migração ([plano de migração](../rust-migration/handoff-10-migration-plan.md)).
- **Erro e retry:** mapear status HTTP, 429, timeouts, erros de schema e content policy para um enum estável; evitar
  retry duplicado entre router, cliente e provider.

### 6.3 TypeScript → Rust

☑️ O SDK TypeScript do MCP usa stdio para processos locais, JSON-RPC em stdin/stdout e recomenda Streamable HTTP
para servidores remotos ([SDK TypeScript](https://ts.sdk.modelcontextprotocol.io/server), [transportes MCP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)).

💭 Ao portar um router/judge TypeScript:

- substituir `Promise`/streams por `async fn`, Tokio e `Stream`, mantendo backpressure e cancelamento;
- preservar exatamente `snake_case`, `null` versus campo ausente, tipos de conteúdo multimodal e campos extras;
- validar que nenhum log vai para stdout: a especificação MCP exige que stdout contenha apenas mensagens MCP
  válidas ([MCP transports](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports));
- separar o adaptador HTTP do domínio, pois `fetch`/SSE de Node e `reqwest`/SSE em Rust diferem em timeout,
  reconexão, headers e cancelamento.

### 6.4 Go → Rust

☑️ O vLLM Semantic Router define um contrato de listeners, YAML canônico, sinais, decisões e ExtProc; o upstream
identifica o router como Go e descreve HTTP/JSON/Unix socket em fronteiras de runtime ([overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md), [design](https://github.com/vllm-project/semantic-router/blob/main/src/model-runtime/docs/design.md)).

💭 No porte de Go para Rust, preservar primeiro o wire contract e as decisões, não goroutines ou estruturas internas:

- gerar/validar schemas OpenAPI/JSON quando existirem;
- mapear concorrência por request para tarefas Tokio, com limites de concorrência e cancellation tokens;
- tornar ordem de avaliação e desempate explícitos, porque `map`/goroutine não deve definir ordem observável;
- manter a separação `frontend → policy router → provider adapter`, mesmo que todos virem crates no mesmo binário;
- testar requests e headers de compatibilidade (OpenAI Chat/Responses, Anthropic Messages) com fixtures reais.

### 6.5 APIs e protocolos a conservar

☑️ A especificação MCP exige JSON-RPC UTF-8 e define stdio e Streamable HTTP; no stdio o cliente lança subprocesso,
mensagens são delimitadas por newline e stdout não pode conter outra coisa ([MCP transports](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)).

☑️ O `rmcp` oficial oferece `transport-io` para stdio, `transport-streamable-http-*` para HTTP e integração com
Tokio/reqwest ([RMCP README](https://github.com/modelcontextprotocol/rust-sdk/blob/main/README.md)).

☑️ O endpoint Anthropic Messages é `POST /v1/messages` e recebe uma lista estruturada de mensagens, conforme a
referência oficial da API ([Anthropic Messages](https://platform.claude.com/docs/en/api/messages)).

☑️ `async-openai` é uma biblioteca não oficial baseada na especificação OpenAPI da OpenAI e suporta tipos/requests
compatíveis com provedores através de configuração e `byot` ([upstream README](https://github.com/64bit/async-openai)).

💭 O Chieko não deve definir “OpenAI-compatible” como se fosse uma especificação completa. O adapter deve declarar
por provedor: endpoint, headers, autenticação, streaming, tool calls, structured output, contagem de tokens, erros,
retry-after e limites de contexto; fixtures devem cobrir cada combinação realmente suportada.

## 7. Recomendação específica e critérios de adoção

### Arquitetura recomendada

```text
MCP/CLI/Web
   │
   ▼
Research workflow ──► RoutePolicy ──► LlmProvider adapter ──► local/cloud model
   │                         │
   │                         ├─ RouteTrace (policy, candidates, reason, cost, latency)
   │                         └─ FallbackPolicy (retry, cooldown, next group, terminal error)
   │
   ├─► Evidence/Report ──► Programmatic checks
   │                    └─► RubricJudge ──► JudgeVerdict + calibration metadata
   │
   └─► SQLite/Markdown: session, source, route/eval records, report
```

💭 O `RoutePolicy` deve ser uma função pura sobre `RouteContext` sempre que possível. O I/O fica em `LlmProvider`,
`Store` e adapters MCP; isso casa com o layout de crates já proposto no handoff de migração ([handoff-10](../rust-migration/handoff-10-migration-plan.md)).

### Fases e critérios

| Fase | Entrega | Critérios de aceite |
|---|---|---|
| 0. Contrato | tipos, schemas, `ProviderId`, `ModelCandidate`, `RouteDecision`, `JudgeVerdict`, golden corpus | Python e Rust serializam os mesmos casos; erros de schema são explícitos; nenhum segredo aparece em logs; cada decisão tem `policy_version`. |
| 1. Router base | regra única, pesos, prioridades, cost/latency budget, retry/fallback/cooldown | testes de decisão puros; property tests para “nunca exceder orçamento”, “privacy local nunca vai cloud” e “fallback termina”; métricas p50/p95 e custo por sessão. |
| 2. Cascata | cheap-first, threshold calibrável, promoção para modelo forte | threshold calibrado no corpus Chieko; registrar taxa de promoção e qualidade; rollback para rota fixa; nenhuma chamada duplicada inesperada. |
| 3. Semantic | embedding/classificador local ou endpoint, classes de tarefa e risco | comparação contra regras e baseline; matriz de confusão por classe; fallback determinístico quando score é desconhecido ou fora da distribuição. |
| 4. Judge | programmatic + pointwise rubric + reference-based | concordância/erro contra casos humanos; reversão pairwise abaixo de limite definido; score, justificativa, evidência e versão reproduzíveis; schema inválido não vira nota silenciosa. |
| 5. Pairwise offline | comparar modelos/prompts, A/B balanceado, Elo/BT exploratório | ordem A/B balanceada, empate explícito, intervalo/bootstrap e relatório de custo; não usar como gate único de segurança. |
| 6. Bandit opcional | exploração adaptativa com feedback | volume mínimo, feedback atrasado modelado, limite diário de custo, `epsilon`/erro fixados, auditoria e kill switch; experimento separado do fluxo de pesquisa. |

### Escolhas concretas

1. **Router embutido próprio:** implementar regras, cascata, cost-aware e fallback em Rust; usar `async-openai` ou
   outro adapter atrás de `LlmProvider`, sem deixar o SDK vazar para modelos Chieko ([async-openai](https://github.com/64bit/async-openai)).
2. **Semantic routing incremental:** começar com classe discreta e score calibrado; só adotar embedding/modelo
   local depois do baseline. O contrato de sinais/decisões do vLLM Semantic Router é uma boa referência, mas seu
   stack Go/Envoy/Kubernetes é grande demais para a primeira entrega ([vLLM overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md)).
3. **Judge híbrido:** programmatic checks para citações, URLs, JSON e limites; rubric pointwise para qualidade;
   reference-based para factualidade e grounding; pairwise apenas para comparação offline ([OpenAI Evals](https://github.com/openai/evals/blob/main/docs/eval-templates.md), [FastChat judge](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md)).
4. **Rust evals:** experimentar `rig-evals` no runner offline, mantendo `JudgeVerdict` próprio e exportação para
   Markdown/JSON/JUnit ([rig-evals](https://docs.rs/rig-evals/latest/rig_evals/)).
5. **MCP:** usar `rmcp` no crate comum após spike de compatibilidade; obedecer stdio e Streamable HTTP da
   especificação, com logs em stderr ([rmcp](https://github.com/modelcontextprotocol/rust-sdk), [MCP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)).
6. **Não adotar agora:** TensorZero como dependência, bandit no caminho crítico, fan-out irrestrito, judge que
   decide transições ou gateway externo obrigatório; cada item adiciona estado operacional antes de haver métricas
   do Chieko ([TensorZero status](https://www.tensorzero.com/), [bandit design](https://www.tensorzero.com/blog/bandits-in-your-llm-gateway/)).

## 8. Limitações e pontos que precisam de validação

- ☑️ O repositório não contém ainda um workspace Cargo nem um adapter de LLM; o estado atual é Python/uv, e a
  migração descrita em `docs/rust-migration/` é plano/documentação, não implementação executada ([workspace](../../pyproject.toml), [plano](../rust-migration/handoff-10-migration-plan.md)).
- ☑️ As versões e superfícies upstream mudam rapidamente; as referências foram consultadas em 2026-12-09, mas
  uma implementação deve fixar versões/commits e repetir `cargo check`, testes de protocolo e testes contra APIs
  reais antes do merge ([RMCP roadmap](https://github.com/modelcontextprotocol/rust-sdk/blob/main/ROADMAP.md), [Rig releases](https://github.com/0xPlaygrounds/rig/releases), [LiteLLM Rust workspace](https://github.com/BerriAI/litellm/tree/main/litellm-rust)).
- ☑️ RouteLLM documenta calibração com Chatbot Arena e benchmarks próprios; isso não prova que seus thresholds ou
  routers funcionem nos prompts de pesquisa do Chieko ([RouteLLM calibration](https://github.com/lm-sys/RouteLLM#threshold-calibration)).
- ☑️ MT-Bench e G-Eval medem tarefas e juízes específicos; seus acordos/correlações não garantem validade para
  factualidade com citações, coleta web, MCP ou relatórios do Chieko ([MT-Bench](https://arxiv.org/abs/2306.05685), [G-Eval](https://arxiv.org/abs/2303.16634)).
- 💭 A recomendação de não usar judge como autoridade única é uma decisão de segurança/integridade do produto; deve
  virar teste e ADR quando o crate for implementado.

## Fontes primárias principais

- [Chieko — arquitetura](../../ARCHITECTURE.md), [workspace](../../pyproject.toml), [interfaces](../../packages/core/chieko_core/interfaces.py), [research engine](../../packages/research-engine/chieko_research_engine/session.py), [MCP research server](../../mcp/research-server/chieko_research_server/server.py).
- [RouteLLM upstream](https://github.com/lm-sys/RouteLLM) e [calibração de threshold](https://github.com/lm-sys/RouteLLM#threshold-calibration).
- [LiteLLM strategies](https://docs.litellm.ai/docs/router/learn/strategies), [reliability/fallbacks](https://docs.litellm.ai/docs/router/learn/reliability) e [Rust core](https://docs.litellm.ai/docs/router/learn/core_and_hosts).
- [vLLM Semantic Router overview](https://github.com/vllm-project/semantic-router/blob/main/website/docs/overview/semantic-router-overview.md), [API](https://github.com/vllm-project/semantic-router/blob/main/website/docs/api/router.md) e [design](https://github.com/vllm-project/semantic-router/blob/main/src/model-runtime/docs/design.md).
- [FastChat LLM judge](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/README.md), [parser/ordem](https://github.com/lm-sys/FastChat/blob/main/fastchat/llm_judge/common.py) e [rating systems](https://github.com/lm-sys/FastChat/blob/main/fastchat/serve/monitor/rating_systems.py).
- [OpenAI Evals templates](https://github.com/openai/evals/blob/main/docs/eval-templates.md), [build-eval](https://github.com/openai/evals/blob/main/docs/build-eval.md) e [fact eval](https://github.com/openai/evals/blob/main/evals/registry/modelgraded/fact.yaml).
- [G-Eval](https://arxiv.org/abs/2303.16634) e [MT-Bench](https://arxiv.org/abs/2306.05685).
- [Rig](https://github.com/0xPlaygrounds/rig), [rig-evals](https://docs.rs/rig-evals/latest/rig_evals/) e [cassettes/testes](https://github.com/0xPlaygrounds/rig/blob/main/tests/README.md).
- [async-openai](https://github.com/64bit/async-openai), [RMCP](https://github.com/modelcontextprotocol/rust-sdk) e [especificação MCP de transportes](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports).
- [TensorZero bandits](https://www.tensorzero.com/blog/bandits-in-your-llm-gateway/) e [status de manutenção](https://www.tensorzero.com/).
