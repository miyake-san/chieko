# Validação das pesquisas sobre o LDR em Rust

> **Data:** 2026-12-09
> **Método:** dois verificadores independentes e adversariais, um por documento. Eles conferiram as afirmações
> contra fontes primárias (docs oficiais, crates.io/docs.rs, GitHub, Hugging Face, specs) e leram uma amostra das
> referências. Juntos, checaram cerca de 80 afirmações e cerca de 50 URLs.
> **Documentos avaliados:**
> - **[A]** [`Implementação do LDR em Rust.md`](Implementação%20do%20LDR%20em%20Rust.md): pesquisa anterior, cerca de
>   380 linhas de texto com 120 referências.
> - **[B]** [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md): deep research
>   com votação. **As correções de [B] já foram aplicadas no próprio arquivo** e estão marcadas com *(rev.)*.
>
> O documento [A] **não foi editado**. As correções dele estão na §2.

Vereditos: **CONFIRMADA** · **PARCIAL** (direção certa, detalhe errado) · **REFUTADA** · **NÃO VERIFICÁVEL**

---

## 1. Resumo

| | [A] Pesquisa anterior | [B] Deep research |
|---|---|---|
| Base factual | Boa. As fontes oficiais existem e quase sempre dizem o que o texto afirma | Boa. A maior parte se sustenta |
| Problemas graves | (1) simulação financeira **sem fonte** (a nota 24 é um placeholder) e com incoerências internas; (2) dois crates da stack "auditada" não servem (`ressrf` é só um nome reservado; `llm-observatory-sdk` está abandonado); (3) compliance exagerado ("bloqueio técnico total", "hard stop", "Ultra em abril") | (1) licença do Nimble **errada** (v3/v4 são não comerciais); (2) benchmark do Laya mal atribuído; (3) números da Qdrant atribuídos ao fastembed-rs, quando são do `cross-encode-rs`; (4) o fastembed-rs não traz ms-marco-MiniLM |
| Conclusões principais | **Se sustentam**, exceto os *números* de margem | **Se sustentam**. As correções reforçam a tese, não a mudam |
| Cobertura | Mais ampla: economia, stack completa, defeitos do LDR | Mais estreita, mas com o classificador (Jev) e limites MCP verificados |

**Pontos em que as duas concordam, todos confirmados:**
- Uma máquina de estados pura (sans-IO) com a LLM atrás de uma porta tipada.
- Assinatura de consumidor da Anthropic e do Google em app de terceiros: inviável.
- *Sign in with ChatGPT* é a única exceção oficial, e é restrita.
- O MCP Sampling foi descontinuado e não tem substituto no protocolo.
- Tool para harness é o melhor ponto de partida.
- Só o replay garante reprodutibilidade.

---

## 2. Documento [A]: o que foi verificado

### 2.1 Compliance e termos

| Afirmação | Veredito | Correção / evidência |
|---|---|---|
| Anthropic bloqueou Pro/Max/**Ultra** para terceiros em **4/abr/2026**, com HTTP 400 | **PARCIAL** | A data e o 400 estão certos ([VentureBeat, 03/04/2026](https://venturebeat.com/technology/anthropic-cuts-off-the-ability-to-use-claude-subscriptions-with-openclaw-and); [gsd-2 #3772](https://github.com/gsd-build/gsd-2/issues/3772)). Mas **não é bloqueio total**: o uso por terceiros passou a ser cobrado como *"extra usage"* pago. **O Ultra não existia em abril**; ele surgiu entre out. e nov. de 2026 como renomeação do Max 20x. O texto de fev/2026 mudou a página *legal-and-compliance* do Claude Code; a §3.7 dos Termos de Consumo é de 2024 ([The Register](https://www.theregister.com/2026/02/20/anthropic_clarifies_ban_third_party_claude_access)). |
| Google proíbe reusar OAuth do Antigravity/Gemini CLI | **CONFIRMADA** | [InfoWorld, 02/12/2026](https://infoworld.com/article/4255695/google-limits-antigravity-bans-to-the-coding-tool-spells-out-banned-agent-setups.html). Ressalvas: a punição ficou restrita à conta Antigravity, e os termos **também proíbem usar o harness "as a raw model proxy for an outside agent loop"**. Isso é relevante para o modo tool. |
| *Sign in with ChatGPT* no DevDay de set/2026, escopo `chatgpt.tokens.use.direct` | **CONFIRMADA** | DevDay de 29/09/2026 com 16 parceiros ([WorkOS](https://workos.com/blog/sign-in-with-chatgpt-plan-usage-scope)). A doc oficial fala em *"limited trial"* para comerciais ([developers.openai.com/siwc](https://developers.openai.com/siwc/quickstart)). |
| Cota unificada ChatGPT/Codex em dez/2026, com **"hard stop"** | **PARCIAL** | O saldo compartilhado existe ([help 20001625](https://help.openai.com/en/articles/20001625-understanding-chatgpt-and-codex-usage-limits)). Não há *hard stop*: o usuário espera, faz upgrade ou compra créditos, e o app recebe 429 `subscription_sharing_usage_limit_exceeded`, com limite semanal por app. |
| Política da OpenAI de 20/nov/2026 sobre intermediários | **PARCIAL** | Fala em *"Approval requirements for model-access intermediaries"* ([help 12092907](https://help.openai.com/en/articles/12092907-november-2026-usage-policies-update)), mas não cita routers/gateways nem diz que a aprovação é prévia. |
| CSA: Windsurf (jun/2025) e Cursor (nov/2026) | **CONFIRMADA** | [CSA research note](https://labs.cloudsecurityalliance.org/research/csa-research-note-ai-access-layer-gatekeeping-concentration/). |

### 2.2 MCP

| Afirmação | Veredito | Evidência |
|---|---|---|
| SEP-2577 descontinua Sampling, Roots e Logging na revisão 2026-07-28, com janela de 12 meses (SEP-2596) | **CONFIRMADA** | [Changelog 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/changelog.md) |
| "Não existe substituto protocolar" para sampling | **CONFIRMADA** | *"The protocol does not define a replacement for requesting completions through the client"* ([client-concepts](https://modelcontextprotocol.io/docs/2026-07-28/learn/client-concepts)) |
| SEP-2567 (handles), SEP-2663 (tasks como extensão), SEP-2575 (`server/discover`) | **CONFIRMADA** | Mesmo changelog |
| "SEP-2575/2567 removeram os pedidos iniciados pelo servidor" | **PARCIAL** | A remoção veio da **SEP-2322 (MRTR, `InputRequiredResult`)** |
| Claude Code 2.1.283 sem sampling (-32601) | **CONFIRMADA**, com fonte fraca | O post do kenimoto se baseia em uma única requisição. O `modelcontextprotocol.info` **não é o site oficial** (o oficial é `.io`). Reforço: a issue [#1785](https://github.com/anthropics/claude-code/issues/1785) continua aberta. |

### 2.3 Economia

| Afirmação | Veredito | Evidência / problema |
|---|---|---|
| Deep research consome de 4 a 15 vezes mais tokens que chat | **CONFIRMADA**, com leve extrapolação | [Anthropic, multi-agent research](https://www.anthropic.com/research/multi-agent-research-system). O número vale para agentes e sistemas multiagente em geral. |
| Preços (Opus 5.5 $4/$20, Sonnet 5.5 $2/$10, Haiku 5.5 $0,10/$0,50, +30% de tokens a partir do 4.7, GPT-5.5 com limite de 272K, o3-deep-research desligado em 23/07/2026) | **CONFIRMADA** | [Pricing](https://platform.claude.com/docs/en/about-claude/pricing). O +30% vem da documentação oficial, não de "análises de mercado". O preço do DeepSeek V4 aparece com uma citação errada (página da Anthropic). |
| **Margens de −64,2% a −422,7%, BYOK com cerca de 90,3%, 16,5×** | **NÃO VERIFICÁVEL** | A única fonte é a **nota 24, `docs.google.com/unknown_url`**, um placeholder. Há duas incoerências internas. (1) O Opus custa exatamente 2× o Sonnet em todas as tarifas, então, com a mesma carga, a margem do Opus seria de cerca de **−213%**, não −422,7%. (2) Com os custos fixos declarados, o BYOK daria cerca de **76%**, não 90,3%. **Trate como ilustração e refaça com premissas explícitas.** |
| ICONIQ e Benchmarkit | **CONFIRMADA** por fonte secundária | spendline.ai |
| 37% e 98,7% de redução de tokens | **CONFIRMADA**, mas citados na nota errada | Vêm de [advanced-tool-use](https://www.anthropic.com/research/advanced-tool-use) e [code-execution-with-mcp](https://www.anthropic.com/research/code-execution-with-mcp) |

### 2.4 Defeitos atribuídos ao LDR

Todas as issues existem: [#4904](https://github.com/LearningCircuit/local-deep-research/pull/4904) (contexto entre threads, corrigida), [#4871](https://github.com/LearningCircuit/local-deep-research/issues/4871) (`check_termination`, corrigida), [#5905](https://github.com/LearningCircuit/local-deep-research/issues/5905) (três estratégias sem dedup, cerca de 170×), [#5917](https://github.com/LearningCircuit/local-deep-research/issues/5917) (dicionários mutáveis, mas o ramo hoje é *dead branch*) e [#6826](https://github.com/LearningCircuit/local-deep-research/issues/6826) (sem orçamento de contexto, PARCIAL: a issue não afirma que há truncagem). O "acúmulo de descritores de arquivo no SQLCipher/WAL" é **documentação de design** (users × 41 e × 121), não bug.

### 2.5 Stack de crates "auditada"

| Crate | Veredito | Nota |
|---|---|---|
| **`ressrf`** | **REFUTADA** | Só `0.0.0-reserved`, sem código. Proteção contra SSRF precisa ser implementada à mão (resolver o IP e bloquear faixas privadas) ou vir de outro crate. |
| **`llm-observatory-sdk`** | **REFUTADA** | Lançamento único em nov/2025, abandonado. Use `tracing` + OpenTelemetry. |
| `rmcp` | **PARCIAL** | O documento cita 3.1.2; a atual é **3.12.1** (02/12/2026). |
| `html-to-markdown-rs` | **PARCIAL** | Usa os parsers astral-tl/astral-html, **não html5ever**. |
| `backoff` | Sem manutenção (RUSTSEC-2025-0012) | Use **`backon`**, como o documento já sugere. |
| SQLCipher | Atenção | `sqlcipher-src` 419.0.6 é afetado pela RUSTSEC-2026-0459/-0502; corrija com **≥420.0.0**. `libsqlite3-sys` ≥0.39.0 e `rusqlite` 0.43.0 (MSRV 1.89). |
| tokio 1.54.1, governor 0.10.4, reqwest 0.13.5, rust-trafilatura 2.2.9 (benchmark autorreportado), pdf_oxide, pdfium-render, sqlite-vec 0.1.9, genai 0.7.7, rstructor, tiktoken (goliajp), tokenx-rs, keyring 4.2, proptest-state-machine | **CONFIRMADAS** | Versões atualizadas na própria tabela. |

### 2.6 sans-IO e saída estruturada

Os artigos de Firezone (sans-IO, sanstun), Beer and Code, Levy Street e MachineLearningMastery existem e dizem o que o documento afirma (**CONFIRMADA**). Há dois detalhes errados:
- No str0m, o *drain* vai até `Output::Timeout`, não até `None`.
- A Levy Street recomenda **um** retry de reparo, não 1 a 2.

### 2.7 Qualidade das referências

| Tipo | Avaliação |
|---|---|
| Primárias oficiais (Anthropic, OpenAI, MCP, RustSec, crates.io) e issues do LDR | Boas, e o conteúdo bate |
| Blogs técnicos (Firezone, kenimoto, etc.) | Razoáveis |
| Blogs de revendedores e gateways (qcode.cc, getnadir, etc.) | **Fracas.** A qcode.cc (nota 11) **não sustenta** o que lhe é atribuído |
| `modelcontextprotocol.info` (notas 29 e 30) | Não oficial |
| **Nota 24** | **Placeholder: sustenta toda a simulação financeira** |

**Conclusões de [A]:**
1. Assinatura de consumidor é inviável: **se sustenta**, sem os exageros.
2. Plano fixo colapsa e BYOK preserva margem: **a direção é plausível, mas os números não estão comprovados**.
3. Tool para harness como ponto de partida: **se sustenta**, com a ressalva do "raw model proxy" do Google.
4. sans-IO: **se sustenta**.

---

## 3. Documento [B]: o que foi corrigido

| # | Seção | Antes | Depois (aplicado) |
|---|---|---|---|
| 1 | §1, §5.1 | Nimble "licença não informada" | v1/v2 Apache-2.0; **v3/v4 CC-BY-NC-4.0**; o 9B é **adaptador LoRA** |
| 2 | §5.1 | Laya 87,5% contra Jev 79,4% | O 87,5% foi medido com **reader de 4B depois de aprender com 4.928 linhas**; o Jev chega a 85,7% com exemplos. Não é comparação equivalente |
| 3 | §5.1 | "mesmo protocolo" | Mesmo endpoint `/v1/systemone`, com 4 diferenças documentadas |
| 4 | §5.2 | fastembed-rs traz ms-marco-MiniLM | Não traz; use `ort` ou `cross-encode-rs` |
| 5 | §5.3 | Latência "Rust (fastembed-rs) contra Python" | O Rust medido é o `cross-encode-rs`; o fastembed comparado é o Python. CoreML é p50 |
| 6 | §5.3 | Licença do Prompt Guard pendente | Llama 3.1 Community License, cerca de 279M parâmetros no total; o sucessor PG2 (22M/86M) é binário e usa a Llama 4 License |
| 7 | §1, §4.2, §7 | SEP-2577 sem revisão definida | Revisão **2026-07-28** (latest), remoção só a partir de cerca de 07/2027 |
| 8 | §1 | "Só o VS Code tinha sampling" | "Entre os grandes clientes"; o Claude Code nunca teve |
| 9 | §4.1 | "Não dependa de Tasks" | Tasks é extensão oficial, e o **Claude Code suporta** (v2.1.304+). Continua opt-in |
| 10 | §4.2 | OpenCode removeu assinaturas | Removeu **também as API keys** |
| 11 | §4.2 | — | Acrescentados o "extra usage" da Anthropic e os termos do Google |
| 12 | §4.2 | *Sign in with ChatGPT* "exige aprovação" | Formulário de interesse e "limited set of partners"; saldo compartilhado e 429 |
| 13 | §2.1 | Tools do LDR "1 a 30 min" | De 30 s a 30 min |
| 14 | §2.2 | Refutação das 32 estratégias | O OVERVIEW diz 32, mas o código tem 5; o defasado é o OVERVIEW |
| 15 | §3.4 | assay-core "remove headers" e "só OpenAI/Anthropic" | O cassette não guarda headers; só *rotula* os dois provedores |
| 16 | §3.4 | seed/temperature pendente | Verificado: **nenhum provedor garante determinismo**; a Anthropic removeu `temperature` na API 2026-10-21 |
| 17 | §3.5 | juncture 0.1.0; Duroxide sem licença | juncture 0.4.0 Apache-2.0; Duroxide 0.2.1 MIT |
| 18 | §4.3 | — | MRTR (SEP-2322) confirma `research_next`/`research_submit` |

**Itens de [B] reconfirmados sem mudança:**
- Limites MCP do Claude Code: 25k tokens, 50k e 500k caracteres, cerca de 11k em erros, 16 MiB.
- Jev hospedado, da TypeSafe, cobrado, que classifica por tier.
- Laya Apache-2.0, com 421M e 322M de parâmetros.
- Regra da Anthropic em *legal-and-compliance*.
- fastembed-rs Apache-2.0, uso síncrono, nota sobre BGEM3Q.
- Duroxide, statig, assay-core (5 modos e JCS) e cagent.
- Flags e filtro de relevância do LDR (lotes de 5, até 10 em paralelo, regex).
- `langgraph-agent` como estratégia padrão e as 8 tools MCP do LDR.

---

## 4. Impacto nas recomendações

1. **Nada muda na arquitetura.** FSM pura, efeitos gravados e replay continuam sendo a resposta, e a verificação
   reforçou isso: sem seed garantido e sem `temperature` na Anthropic.
2. **O modo B (tool) continua sendo a fase 1.** O MRTR e a descontinuação do sampling confirmam o padrão
   `research_next`/`research_submit`. Agora o Tasks é uma *otimização* disponível no Claude Code.
3. **Classificadores:**
   - **Nimble v3/v4 fora** por causa da licença não comercial.
   - **Laya** continua candidato a roteador opcional, mas sem número confiável de acurácia.
   - Para injection, avalie o **Prompt Guard 2 22M**, menor e binário. Ele usa a Llama 4 License; verifique se ela é
     compatível com a distribuição do Chieko.
4. **Stack:**
   - Não usar `ressrf` nem `llm-observatory-sdk`.
   - Fixar `rmcp` ≥3.12 e `sqlcipher-src` ≥420.
   - Trocar `backoff` por `backon`.
5. **Economia:** não use os percentuais de [A] em nenhuma decisão. Se o modo A2 (assinatura do app) voltar à mesa,
   refaça a simulação com premissas explícitas.
