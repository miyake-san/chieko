# Handoff 10 — Síntese: plano de migração para Rust

> **Série:** Chieko → Rust · **Documento de fechamento da varredura**
> Consolida os handoffs 01–09 em: achados prioritários, layout de crates, plano em fases,
> estratégia de convivência Python⇄Rust, registro de riscos e esqueleto da ADR-007.
> **Premissa:** a decisão de migrar para Rust **já foi tomada pelo dono do projeto**; este documento
> planeja *como*, e aponta onde o repositório contradiz a si mesmo.

---

## 1. O que a varredura concluiu

1. **Tamanho viável:** ≈ 3,2 mil linhas de Python de produção, 12 membros no workspace, 18 tools MCP,
   6 comandos CLI, 6 rotas web. Reescrita completa é tratável; o custo está em **paridade de contrato**
   e em **testes que não existem**, não no volume.
2. **O contrato real é de dados e de protocolo**, não de API Python: arquivos `.md` + frontmatter
   (handoff 03 §2), DDL SQLite (03 §3, 05 §2.1) e JSON-RPC/MCP (07). Tudo o mais é reescrevível.
3. **Muito do que parece escopo é morto** (decidir não portar): 4 de 6 interfaces do core, ~10 campos de
   config, `configure_logging`/`get_logger`, `load_by_title`, `dateutil`, `markdown`, 3 dependências
   entre pacotes sem import, e o pacote `knowledge-graph` inteiro (**zero consumidores**).
4. **O Python tem defeitos sérios**, vários de segurança. Portá-los "bug a bug" seria um erro; o plano
   trata a migração como **portar contrato + corrigir defeitos**, com uma lista explícita de mudanças.
5. **A governança bloqueia:** a ADR-001 (R4) diz "manter Python/uv". Sem **ADR-007**, o repositório
   viola o próprio processo (ADR-000).
6. **Oráculo fraco:** CLI, web, coletor HTTP e handlers MCP têm 0 testes; nada foi executado nesta
   varredura (sem `.venv`). O primeiro passo técnico é **gerar um golden corpus** rodando o Python.

## 2. Achados prioritários (todos os handoffs, ordenados)

### 🔴 Segurança — corrigir já, independentemente da migração

| ID | Onde | Resumo |
|---|---|---|
| MCP-1 | `obsidian-server` `read_vault_note` | leitura de **qualquer arquivo** (`../`, caminho absoluto) |
| MCP-2 | `obsidian-server` `write_vault_note` | **escrita arbitrária** de arquivos |
| MCP-3 | `filesystem-server` `_safe_path` | `startswith` por string aceita diretório irmão com mesmo prefixo (`/h/vault-evil`) |
| WEB-1 | `apps/web/main.py` | bind em `0.0.0.0:8080`, **sem autenticação**, com `POST`/`DELETE` |
| RE-7 | `SourceCollector` (→ `collect_source`, `fetch_page`) | **SSRF** + sem limite de bytes (RE-8) |

### 🔴 Integridade de dados / crash em uso normal

| ID | Resumo |
|---|---|
| KB-3 | **Não existe `reindex`** (ADR-002 o chama de "não-negociável"): notas à mão nunca são indexadas; perder o DB perde busca/listagem |
| KB-4 / MCP-4 | notas com data YAML sem aspas **derrubam** o parser/`read_vault_note`; `tags` escalar itera caracteres |
| KB-7 | `merge_tags`/`delete_tag` mudam só o SQLite; o Markdown (verdade) fica inconsistente |
| KB-1 | busca FTS5 com sintaxe crua (`foo-bar`, `C++`) estoura exceção |
| RE-1 | `add_source`/`add_note` com read-modify-write sem transação → perda de atualização |
| RE-12 | `CitationTracker` crasha com `author`/`title` só de espaços |

(Os 🟠/🟡/⚪ estão nas tabelas de cada handoff.)

## 3. Layout de crates proposto

```
chieko/                        (Cargo workspace; Python permanece até o corte — ver §5)
├─ Cargo.toml
└─ crates/
   ├─ core/            chieko-core         modelos serde, config, erros, tracing (stderr)        [handoff 02]
   ├─ store/           chieko-store        DDL+migrações de TODAS as tabelas, Markdown, Vault,
   │                                       FTS, tags, reindex                                    [handoff 03]
   ├─ web-fetch/       chieko-web-fetch    reqwest + scraper, SSRF guard, limite de bytes        [handoff 05 §3]
   ├─ research/        chieko-research     sessões, CitationTracker, ReportGenerator             [handoff 05]
   ├─ mcp-common/      chieko-mcp-common   loop stdio (rmcp), ToolRegistry, safe_join, respostas [handoff 07]
   ├─ mcp-knowledge/   bin chieko-knowledge-server                                               [handoff 07]
   ├─ mcp-research/    bin chieko-research-server
   ├─ mcp-web-search/  bin chieko-web-search-server   (depende de web-fetch, NÃO de research)
   ├─ mcp-filesystem/  bin chieko-filesystem-server
   ├─ mcp-obsidian/    bin chieko-obsidian-server     (ou fundido ao filesystem — D-mcp-3)
   ├─ cli/             bin chieko                                                                [handoff 08]
   ├─ web/             bin chieko-web                                                            [handoff 08]
   ├─ article/         chieko-article     (fase tardia)                                          [handoff 06]
   └─ graph/           chieko-graph       (fase tardia / sob demanda)                            [handoff 04]
```

Por que `store` único: a ADR-002 (§Migration 3) exige um módulo central de acesso a dados; hoje
`research-engine` o contorna com `aiosqlite` direto. Uma só camada de migrações também evita o
problema de "quem cria cada tabela". `web-fetch` separado corta a dependência artificial
`web-search-server → research-engine → aiosqlite`.

## 4. Plano em fases

Tamanhos relativos (**S** ≤ dias · **M** ≈ 1–2 semanas · **L** > 2 semanas de uma pessoa); são
ordens de grandeza, não compromisso — o primeiro spike deve recalibrá-los.

### Fase 0 — Pré-requisitos (bloqueantes)  · M

| # | Tarefa | Saída | Ref. |
|---|---|---|---|
| 0.1 | Confirmar toolchain (`rustc --version`; não verificado) | versão/MSRV fixados | 01 §3 |
| 0.2 | Redigir **ADR-007** + emendar R4 da ADR-001 | ADR `Accepted` | §7 |
| 0.3 | `uv sync --frozen` e **rodar** servidores/CLI/testes do Python; confirmar que os servidores iniciam com **`mcp 2.0.0`** | baseline verde ou lista de falhas | 07 §1 |
| 0.4 | Gerar e commitar o **golden corpus** (vault, DB, saídas MCP/CLI/web, relatório/artigos com relógio fixo) | `tests/golden/` | 09 §2 |
| 0.5 | Spike `rmcp` (stdio, `tools/list`, `tools/call`, `isError`) contra Claude Desktop/Copilot | go/no-go do SDK | 07 §6 |
| 0.6 | Spike YAML (`serde_yaml_ng` × `serde_norway` × `saphyr`) com a suíte de frontmatter | parser escolhido | 03 §8 |
| 0.7 | Decidir D1–D6 (handoff 01 §6) | decisões registradas | 01 §6 |
| 0.8 | **Hotfix em Python** dos 🔴 de segurança (MCP-1/2/3, WEB-1) — ver nota abaixo | PR no Python | §2 |

> **Nota (0.8):** a migração levará semanas; as vulnerabilidades existem **hoje** nos servidores que
> o README manda registrar no Claude Desktop/Copilot. Corrigir no Python é pequeno (uma função
> `safe_join`, bind `127.0.0.1`) e independe da decisão sobre Rust. **Não foi feito nesta sessão** —
> pedido era apenas varredura + handoffs.

### Fase 1 — `core` + `store` (+ `reindex`)  · L   *(maior risco; ordem inegociável)*

`chieko-core` (modelos, config, tracing em stderr) → `chieko-store` (DDL idêntico, parser tolerante,
escrita atômica, WAL+`busy_timeout`, FTS com consulta segura, `reindex`).
**Saída:** Rust lê o golden corpus; Python lê o que o Rust escreve (teste cruzado em CI); KB-1/3/4/7/9/12
corrigidos com testes. Checklists: handoff 02 §9 e 03 §10.

### Fase 2 — `web-fetch` + `research`  · M

Coletor com SSRF guard e teto de bytes (servidor HTTP local nos testes), sessões atômicas,
`CitationTracker` com `IndexMap`, `ReportGenerator` com relógio injetável. **Saída:** snapshots idênticos
ao golden; RE-1/7/8/12 corrigidos. Checklist: handoff 05 §8.

### Fase 3 — Servidores MCP  · L

Primeiro `mcp-common` + `mcp-knowledge` (esqueleto andante, como a ADR-001 manda), depois
`research`, `web-search`, `filesystem`, `obsidian`. **Saída:** `tools/list` idêntico (snapshot),
"stdout limpo", budget ≤ 20, `safe_join` com bateria de traversal, modo somente-leitura.
Checklist: handoff 07 §9.

### Fase 4 — CLI  · M      ·      Fase 5 — API Web  · M

Checklists: handoff 08 §5. (Podem ocorrer em paralelo após a fase 2.)

### Fase 6 — `article` e `graph`  · M (sob demanda)

Só quando houver consumidor (hoje não há): D-ag-1 e D-kg-1. Podem ficar **fora** da primeira release Rust.

### Fase 7 — Corte e limpeza  · M

Atualizar configs de cliente (binários Rust), README/ARCHITECTURE/CONTRIBUTING/copilot-instructions
(handoff 09 §5), CI Rust como único, remover `packages/ mcp/ apps/ pyproject.toml uv.lock`, release
com binários (cargo-dist). Marcar ADR-007 e a emenda da ADR-001 como `Accepted`.

## 5. Convivência Python ⇄ Rust durante a migração

- **Mesmo vault e mesmo `chieko.db`** compartilhados; regras: DDL aditivo-apenas, datas YAML **entre aspas**,
  nenhuma coluna removida/renomeada, Rust abre o DB em WAL (o Python **não** usa WAL — misturar escritores
  exige `busy_timeout` no Rust e cautela: fazer a troca **por servidor**, não deixar dois escritores
  concorrentes sobre o mesmo DB sem WAL).
- **Cutover por servidor MCP:** o cliente MCP (Claude/Copilot) referencia comando por servidor; trocar
  `uv run chieko-knowledge-server` por `chieko-knowledge-server` é reversível a cada passo.
- **Mesmos nomes de binário** (D-mcp-5) preservam configs de usuário.
- **CI dual** enquanto coexistirem: pytest (Python) + cargo (Rust) + job de **teste cruzado**.

## 6. Registro de riscos

| # | Risco | Prob. | Impacto | Mitigação |
|---|---|---|---|---|
| R1 | SDK `rmcp` imaturo/divergente do protocolo usado pelos clientes | M | Alto | spike 0.5; fallback: JSON-RPC mínimo próprio sobre stdio (superfície pequena: 3 métodos) |
| R2 | `mcp 2.0.0` mudou a API e os servidores Python nem sobem hoje | M | Médio | tarefa 0.3; o oráculo passa a ser o `tools/list` real |
| R3 | Divergência sutil de YAML/frontmatter quebra vaults existentes | M | **Alto** | golden + teste cruzado nos dois sentidos + parser tolerante |
| R4 | Corrupção/lock de SQLite com Python e Rust escrevendo juntos | M | Alto | cutover por servidor; WAL+busy_timeout; `reindex` como rede de segurança |
| R5 | Ganho de performance pequeno (carga é I/O-bound) frustra a expectativa | Alta | Baixo | registrar motivação real na ADR-007 (binário único, sem Python/uv, tipagem) |
| R6 | Escopo infla (portar item morto, "aproveitar para" ADR-005/006) | Alta | Médio | regra: só portar com consumidor; features de ADR vão para backlog pós-paridade |
| R7 | Corrigir bugs muda comportamento que algum agente/usuário usa | B | Médio | changelog explícito de mudanças deliberadas; manter textos fixos (`Item not found.`) |
| R8 | Comportamento de bibliotecas Python (PyYAML/BS4/Rich/Jinja2) inferido incorretamente | M | Médio | itens 🔶 só viram fato após o golden (0.4) |
| R9 | Mantenedor único: custo de manter dois mundos por muito tempo | M | Médio | fases curtas, corte por servidor, aposentar o Python logo após a Fase 5 |

## 7. Esqueleto da ADR-007 (seguindo `docs/adr/template.md`)

**Título:** "Rewrite the platform in Rust" · **Status:** Proposed → Accepted na PR que iniciar a Fase 1.

- **Problem Statement:** motivação **declarada pelo dono** (a registrar: p.ex. binário único sem
  Python/uv, segurança de memória/tipos, desempenho de startup, aprendizado). Conflito com ADR-001 R4.
- **Requirements (sugestão):** R1 manter formato de vault e DB (ADR-002) · R2 manter topologia
  multi-servidor e budget (ADR-001) · R3 stdio MCP funcionando em Claude/Copilot/Cursor (ADR-004) ·
  R4 migração incremental e reversível · R5 zero infraestrutura paga · R6 corrigir os defeitos 🔴 sem
  esperar o fim da migração.
- **Constraints:** mantenedor único; local-first; MIT; sem quebrar configs de usuário.
- **Alternativas (≥ 3, 9 dimensões cada):**
  - **A — Reescrita total (big-bang)** em Rust.
  - **B — Reescrita incremental (strangler)** por crate/servidor, convivendo no mesmo repo *(recomendada neste handoff)*.
  - **C — Manter Python** e endurecer (corrigir 🔴, adicionar `reindex`, empacotar com `uv tool`/PyInstaller) — é a **linha de base honesta** contra a qual o ganho do Rust deve ser medido.
  - **D — Núcleo em Rust + camada Python** (PyO3/maturin): mantém o ecossistema MCP Python, troca só `store`/parser.
- **Grill Me (pontos a enfrentar):** a carga é I/O-bound (ganho de CPU limitado); `rmcp` vs SDK Python
  em maturidade; custo de manter dois mundos; a ADR-005/006 (workflows com LLM) tende a ser **mais fácil
  em Python** — onde fica essa fronteira?; risco de bug-a-bug vs. correção.
- **Decisão / Migration Path:** o plano da §4; **Future Evolution:** gatilhos para reabrir (ex.: `rmcp`
  inviável → alternativa D).

## 8. Decisões que só o dono pode tomar (resumo)

| # | Pergunta | Default sugerido |
|---|---|---|
| D1 | Big-bang ou strangler? | strangler |
| D2 | Mesmo repo ou novo? | mesmo repo, `crates/` |
| D3 | 1 binário por servidor + `chieko` + `chieko-web`? | sim |
| D4 | SDK MCP | `rmcp`, após spike |
| D5 | Portar itens mortos? | não |
| D6 | Motivação / critérios de sucesso | registrar na ADR-007 |
| D-core-1 | Camada de storage síncrona + `spawn_blocking`? | sim |
| D-kb-1 | Corrigir KB-1/3/4/7/9/12 em vez de paridade bug-a-bug? | corrigir |
| D-mcp-1 | Corrigir MCP-1/2/3/4 antes de qualquer paridade? | sim |
| D-mcp-3 | Fundir `obsidian-server` em `filesystem-server`? | decidir na ADR-007 |
| D-app-4 | Corrigir CLI-0..3 e WEB-1 na portagem? | sim |
| — | **Hotfix em Python dos 🔴 de segurança agora?** | **sim** (fora do escopo desta varredura) |

## 9. Por onde recomeçar (para quem pegar este trabalho)

1. Ler **este** handoff e o 01; depois o 03 (maior risco) e o 07 (maior superfície de segurança).
2. Executar a Fase 0 na ordem 0.3 → 0.4 → 0.1 → 0.5/0.6 (o golden desbloqueia todo o resto) → 0.2/0.7.
3. Tratar 0.8 em paralelo, em PR separado no Python.
4. Só então abrir o workspace Cargo e começar `chieko-core`.

> **Limitações desta varredura (para não confiar além do devido):** nenhum código foi executado
> (sem `.venv`, `uv sync` não foi rodado); a checagem do toolchain Rust foi bloqueada pelo classificador
> de permissões da sessão; comportamentos de PyYAML/python-frontmatter/Rich/BeautifulSoup/Jinja2/
> SDK `mcp` estão marcados 🔶 (inferidos) e devem ser confirmados pelo golden corpus.

---
Anterior: [`handoff-09`](handoff-09-tests-ci-tooling.md) · Índice: [`README.md`](README.md)
