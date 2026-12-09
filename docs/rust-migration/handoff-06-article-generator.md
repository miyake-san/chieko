# Handoff 06 — `packages/article-generator` (templates Jinja2)

> **Série:** Chieko → Rust
> **Alvo Rust sugerido:** crate `chieko-article-generator` (`crates/article-generator`) — **prioridade baixa**
> **Arquivos varridos:** `generator.py` (110 l.), `templates.py` (176), `pyproject.toml`,
> `tests/unit/test_article_generator.py` (86), `examples/workflows/article_generation.py`
> **Status da varredura:** concluída. Saída exata do Jinja2 **não foi executada** (🔶).

---

## 1. Papel e consumidores

Gera um **esqueleto Markdown** (scaffold) de artigo a partir de `KnowledgeItem`s, sem LLM. O
próprio docstring diz que LLM entra por *subclasse*. Consumidores (grep em `mcp/`, `apps/`,
`examples/`): **apenas** `examples/workflows/article_generation.py`. Não há tool MCP nem comando de
CLI (ROADMAP: "MCP tools for article generation" aberto). O resultado **não é persistido** em lugar nenhum.

Observações de dívida:
- Não herda `ArticleGeneratorInterface` (mas tem o mesmo formato).
- `pyproject` depende de `chieko-knowledge-base` e `chieko-research-engine`, **que não são importados**
  (dependências mortas; só `chieko_core` e `jinja2` são usados).
- Todo o "ADR-005" (workflow tiered, gates de citação, evaluator-optimizer) **não existe**.

## 2. `ArticleGenerator`

### `generate(knowledge_items, article_type, title=None, additional_context=None) -> Article`

1. `derived_title = title or _derive_title(...)`
   - sem itens: `"Untitled " + article_type.value.replace("_"," ").title()` (ex.: `Untitled Blog Post`);
   - com itens: títulos dos **3 primeiros** unidos por `" & "`.
2. `outline = generate_outline(derived_title, article_type)` (o `topic` é **ignorado**).
3. `content = TemplateEngine.render(...)` (ver §3).
4. `sources` = concatenação **sem deduplicar** de `item.sources` na ordem dos itens.
5. `tags` = `list({t.name: t for item in items for t in item.tags}.values())` → **dedup por nome**;
   a **posição** é a da primeira aparição, mas o **objeto** é o da **última** (afeta `color/description`).
6. Retorna `Article(title, content, article_type, outline, sources, tags)` — `session_id=None`,
   `metadata={}`.

### `generate_outline` — tabelas estáticas (parte do contrato)

| Tipo | Seções (nesta ordem) |
|---|---|
| `technical` | Introduction · Background & Motivation · Architecture Overview · Implementation Details · Usage Examples · Performance Considerations · Conclusion · References |
| `blog_post` | Hook / Opening · Problem Statement · Solution Overview · Deep Dive · Real-World Examples · Key Takeaways · Call to Action |
| `executive_summary` | Executive Summary · Key Findings · Recommendations · Next Steps |
| `linkedin_post` | Opening Hook · Key Insight · Supporting Points · Call to Action |
| `research_report` | Abstract · Introduction · Research Questions · Methodology · Findings · Discussion · Conclusion · References |

(Fallback `["Introduction","Content","Conclusion"]` é inalcançável: os 5 tipos estão cobertos.)

## 3. `TemplateEngine.render` — onde mora o risco da portagem

`jinja2.Environment(undefined=jinja2.Undefined)`, **sem** `autoescape`, **sem** `trim_blocks`/
`lstrip_blocks` (defaults do Jinja2 ⇒ blocos `{% … %}` em linha própria deixam linhas em branco).
Template escolhido por `article_type` (5 templates em string; `.get(..., TECHNICAL)` inalcançável).

### Variáveis de contexto

| Var | Cálculo |
|---|---|
| `title`, `outline`, `knowledge_items` | direto |
| `sources` | `[s for item in items for s in item.sources]` (sem dedup) |
| `tags` | `", ".join(list({t.name for ...}))` — **conjunto → ordem não determinística** (AG-1) |
| `intro_content` | `additional_context or ((items[0].summary or items[0].content[:200]) if items else "")` |
| `now` | `datetime.now(UTC).strftime("%Y-%m-%d")` |

### Estrutura dos 5 templates (resumo; texto completo em `templates.py`)

| Tipo | Frontmatter | Corpo |
|---|---|---|
| `technical` | `title`, `type: technical`, `date`, `tags: [..]` | `# título`; para cada seção `## s` + `<!-- TODO: Expand … -->` (+ `intro_content` se `s == "Introduction"`); `## Source Notes` com `### título` e `{{ item.summary or item.content[:300] }}...`; `## References` com `- [título](url or "#")` |
| `blog_post` | `title`, `type`, `date`, `tags` | `# título`; seções com `<!-- TODO: Write this section -->` (ignora os itens) |
| `executive_summary` | `title: "… — Executive Summary"`, `type`, `date` (sem tags) | `# Executive Summary: …`, `intro_content`, `## Key Findings` com `- **título**: summary or "See notes."`, `## Recommendations`/`## Next Steps` com TODO |
| `linkedin_post` | `title`, `type`, `date` | `# LinkedIn Post Draft: …`, `🔑 **título**`, `intro_content`, "Key insights:" + `✅ título` (3 primeiros itens), CTA e hashtags `#AI #Research #KnowledgeManagement` |
| `research_report` | `title`, `type`, `date` | `# título`, `## Abstract` + `intro_content`, seções com `<!-- TODO: Expand -->`, `## References` com `- {{author or "Unknown"}} ({{ published_at.year if published_at else "n.d." }}). *{{title}}*. {{url or ""}}` |

### Pegadinhas

| ID | Sev. | Problema | Recomendação |
|---|---|---|---|
| AG-1 | 🟠 | `tags` vem de `set` → ordem varia entre execuções (hash randomization) → frontmatter não reproduzível | Rust: ordem de **primeira aparição** (`IndexSet`); parity-tests não podem depender da ordem do Python |
| AG-2 | 🟠 | `title: "{{ title }}"` **sem escape**: título com `"` ou `\n` gera YAML inválido | Escapar para YAML na emissão (mudança deliberada) |
| AG-3 | 🟡 | `...` é sempre anexado após `item.summary or content[:300]`, mesmo se o texto tiver < 300 chars | Manter para paridade (golden); decidir depois |
| AG-4 | 🟡 | `now` e `Generated` dependem do relógio → não testável | Injetar `now: NaiveDate/DateTime<Utc>` na API |
| AG-5 | 🟡 | `source.published_at.year` acessa **atributo de datetime** no template | **Armadilha de Rust:** objetos serializados no `minijinja` viram string/mapa; `.year` não existe. Pré-computar `year: Option<i32>` num struct de contexto (`#[derive(Serialize)] struct SourceCtx`) |
| AG-6 | 🟡 | `content[:300]`/`[:200]` fatiam por **code points** | Rust: `chars().take(n)` (nunca `&s[..n]`, que é por bytes e pode dar panic em UTF-8) |
| AG-7 | ⚪ | `generate_outline` e `generate` são `async` sem I/O; parâmetro `topic` ignorado | Rust: funções síncronas |
| AG-8 | ⚪ | Mesma `Source` aparece repetida em `sources` se estiver em 2 itens (e `Source.id` muda a cada leitura do Markdown — KB-5) | Opcional: dedup por `(url,title)` |

## 4. Mapeamento para Rust

| Python | Rust |
|---|---|
| Jinja2 | **`minijinja`** (sintaxe compatível: `{% for %}`, `{% if %}`, `or`, fatias `[:n]`, `x if c else y`). Alternativa `tera` (sintaxe parecida, divergências maiores) |
| `Environment(autoescape=False)` | `Environment::new()` + `set_auto_escape_callback(|_| AutoEscape::None)` |
| defaults de whitespace | `minijinja` default = `trim_blocks=false`, `lstrip_blocks=false`, `keep_trailing_newline=false` (espelha Jinja2) — **validar por golden** |
| Templates em string | `include_str!("templates/technical.md.j2")` (arquivos separados, mais fáceis de revisar) |
| `Undefined` silencioso | `UndefinedBehavior::Lenient` (default) |

**Alternativa a considerar:** como os 5 templates são pequenos e a lógica é simples, **gerar o
Markdown em código Rust puro** (`format!`/`write!`) elimina a dependência de template engine e o
risco AG-5/AG-6 — ao custo de perder "templates editáveis" (que hoje **não são** configuráveis pelo
usuário: estão hardcoded em Python). Recomendação: manter `minijinja` apenas se houver plano concreto
de templates customizáveis (ADR-005 sugere workflows, não templates de usuário); caso contrário, código puro.

## 5. Testes existentes

5 testes: artigo técnico (título, tipo, outline > 0, "Introduction" no conteúdo), blog (tipo/título),
`generate_outline` (contém "Introduction"), executive summary ("Executive Summary" no conteúdo),
coleta de sources (≥ 1). **Todos frouxos** — não verificam o corpo renderizado.
**No Rust:** snapshots (`insta`) dos 5 tipos × {com/sem itens, com/sem `additional_context`, com/sem
sources, unicode} com relógio fixo; teste de propriedade para AG-6 (strings com emoji/acentos > 300 chars).

## 6. Decisões em aberto

| ID | Decisão | Recomendação |
|---|---|---|
| D-ag-1 | Portar na 1ª fase? | **Não.** Sem consumidor de produção; portar após CLI/MCP, ou junto da "feature de artigo" real (ADR-005) |
| D-ag-2 | `minijinja` ou código puro (§4)? | Código puro, salvo templates configuráveis planejados |
| D-ag-3 | Corrigir AG-1/AG-2 | Sim (determinismo + YAML válido), registrando no changelog |

## 7. Checklist de aceite (quando portado)

- [ ] 5 outlines idênticos às tabelas de §2
- [ ] Snapshots dos 5 tipos revisados manualmente contra a saída do Python (golden gerado com `PYTHONHASHSEED=0`)
- [ ] Ordem de tags determinística; título com aspas gera YAML válido
- [ ] Sem `panic` em UTF-8 multibyte nos cortes de 200/300 chars

---
Anterior: [`handoff-05`](handoff-05-research-engine.md) · Próximo: [`handoff-07-mcp-servers.md`](handoff-07-mcp-servers.md)
