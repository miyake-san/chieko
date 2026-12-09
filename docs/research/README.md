# Pesquisas: motor de deep research do Chieko em Rust

| Documento | Assunto | Situação |
|---|---|---|
| [`ldr-rust-fsm-byok-vs-tool-classificador.md`](ldr-rust-fsm-byok-vs-tool-classificador.md) | LDR em Rust com FSM determinística; BYOK vs. tool MCP; classificadores (Jev) | Verificado e revisado em 2026-12-09 |
| [`Implementação do LDR em Rust.md`](Implementação%20do%20LDR%20em%20Rust.md) | Pesquisa anterior: sans-IO, economia, stack, modelos de produto | **Não editado.** Leia junto com a validação; os números de margem não têm fonte |
| [`validacao-das-pesquisas.md`](validacao-das-pesquisas.md) | Verificação adversarial dos dois documentos acima | — |
| [`durable-execution-restate.md`](durable-execution-restate.md) | Restate, Temporal, Duroxide, DBOS e Golem vs. event log próprio | Recomendação: log SQLite/Postgres + `EffectRuntime`; Restate como adaptador opcional |
| [`arquitetura-componentizada-k8s-kcl.md`](arquitetura-componentizada-k8s-kcl.md) | Modelo KRM sem exigir K8s, reconcilers, KCL, plugins WASM | Recomendação: adotar o modelo, não a infraestrutura; KCL e k8s como features opcionais |
| [`memoria-exportavel-okf.md`](memoria-exportavel-okf.md) | Memória por iteração em OKF v0.3 + Skill + brief para SessionStart | Recomendação: projeção pura do log + exportadores plugáveis |
| [`strands-agents-avaliacao.md`](strands-agents-avaliacao.md) | Strands Agents SDK (Python/Rust): integração e análise de overkill | Recomendação: overkill no núcleo; usar no máximo em `examples/` ou adaptador BYOK opcional |

**Ordem de leitura sugerida:** validação → FSM/BYOK → durable execution → arquitetura → memória.

Marcas usadas: ✅ verificado · ☑️ extraído ou relido da fonte · 💭 inferência · ❌ refutado · *(rev.)* corrigido na
revisão.
