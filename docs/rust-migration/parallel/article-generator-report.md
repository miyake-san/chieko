# Relatório — `chieko-article-generator` (`handoff-06`)

> **Data:** 2026-12-09 · `rustc 1.100.1`, edition 2024, sem `unsafe` · `git commit/push/stash/reset` não executados.
> **Escopo editado:** somente `crates/article-generator/**` e este arquivo. `Cargo.toml` da raiz, `MEMORY.md` e `crates/core/**` não foram editados.
> **Build isolado:** `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-article`, sempre `-p chieko-article-generator`.

---

## 1. Arquivos criados

| Arquivo | Conteúdo |
|---|---|
| `crates/article-generator/Cargo.toml` | Manifesto do crate `chieko-article-generator` (detectado via glob `crates/[!k]*` do workspace) |
| `crates/article-generator/src/lib.rs` | Exportação pública (`ArticleGenerator`, `generate_outline`, `Article`, `ArticleType`, `ArticleError`) e docstring do módulo |
| `crates/article-generator/src/model.rs` | Modelos `ArticleType` (5 variantes + `as_str`/`Display`/`FromStr`/`serde`), `Article`, `ArticleError`, `SourceCtx` (`AG-5`), `RenderContext` |
| `crates/article-generator/src/templates.rs` | Renderizador puro em Rust para os 5 templates (`Technical`, `BlogPost`, `ExecutiveSummary`, `LinkedInPost`, `ResearchReport`), `truncate_chars` (`AG-6`) e `escape_yaml_inner` (`AG-2`) |
| `crates/article-generator/src/generator.rs` | `generate_outline` (`AG-7`) e `ArticleGenerator::generate` síncrono com `now` injetado (`AG-4`), `IndexMap` determinístico (`AG-1`) e derivação de título |
| `crates/article-generator/tests/generator_tests.rs` | 6 testes: 5 outlines, round-trip `serde`/`FromStr`, paridade byte a byte com a saída do Jinja2 do legado para os 5 tipos (com itens e vazio), derivação de título/contexto extra, escape YAML hostil + truncamento UTF-8 multibyte |
| `docs/rust-migration/parallel/article-generator-report.md` | Este relatório |

---

## 2. Dependências adicionadas (apenas em `crates/article-generator/Cargo.toml`)

- `chieko-core = { path = "../core" }`
- `chrono = { version = "0.4", default-features = false, features = ["clock", "serde", "std"] }`
- `indexmap = "2"`
- `serde = { version = "1", features = ["derive"] }`
- `serde_json = "1"`
- `thiserror = "2"`
- `uuid = { version = "1", features = ["v4", "serde"] }`

> **Nota sobre `minijinja`:** `minijinja` não estava presente no cache local (`~/.cargo/registry`) neste ambiente sem rede; seguindo a alternativa explícita recomendada no `docs/rust-migration/handoff-06-article-generator.md` (§4 e decisão `D-ag-2`: *"Código puro, salvo templates configuráveis planejados"*), a renderização foi implementada em Rust puro (`src/templates.rs`) reproduzindo **byte a byte** a saída do Jinja2 de `.legacy-python/packages/article-generator/chieko_article_generator/templates.py`.

---

## 3. Desvios e decisões (`AG-1`..`AG-8`)

| ID | Decisão aplicada | Observação |
|---|---|---|
| **AG-1** | Tags em ordem determinística (`IndexMap`) | Preserva ordem de primeira aparição; ocorrências repetidas do mesmo `name` atualizam os metadados (`color`/`description`) mantendo a 1ª posição (comportamento de dict ordenado no Python ≥ 3.7, sem aleatoriedade de `set`). |
| **AG-2** | Escape YAML seguro em `title` | `escape_yaml_inner` escapa `\`, `"`, controles C0/C1, `U+007F`, `U+2028` e `U+2029` antes de inserir entre aspas no frontmatter (`title: "..."`). Títulos sem caracteres especiais saem byte a byte idênticos ao Python. |
| **AG-3** | Sufixo `...` em `Source Notes` mantido | Mantido mesmo para notas `< 300` caracteres por paridade com o template legado (`technical`). |
| **AG-4** | Relógio injetado (`now: DateTime<Utc>`) | Sem chamada a `Utc::now()` dentro de `generate`, tornando `date` e `created_at` testáveis e determinísticos (`id` usa `Uuid::new_v4()`). |
| **AG-5** | `SourceCtx::year` pré-computado | `published_at.map(|dt| dt.year())` resolvido em Rust em `model.rs`, sem reflexão/acesso dinâmico a atributo em template. |
| **AG-6** | Fatiamento UTF-8 por `chars().take` | `truncate_chars` usa `.char_indices().nth(max_chars)`, evitando pânico em emojis e acentos nos limites de 200 e 300 caracteres. |
| **AG-7** | API síncrona | `generate` e `generate_outline` são funções síncronas (sem `async`/I/O). |
| **AG-8** | Fontes sem deduplicação | Concatenação de `item.sources` na ordem de entrada preservada igual ao Python. |
| **D-ag-2** | Renderização pura em Rust (sem `minijinja`) | Ver §2; permite compilação 100% offline sobre crates já cacheadas no workspace com paridade byte a byte verificada contra Jinja2 real do legado. |
| **Isolamento** | `Article`, `ArticleType`, `ArticleError` no crate | Definidos em `chieko-article-generator` sem editar `crates/core` (mantendo isolamento entre agentes paralelos). |

---

## 4. Comandos executados e saída resumida

```text
$ export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-article
$ cargo fmt -p chieko-article-generator -- --check
(exit 0, sem saída)

$ cargo clippy -p chieko-article-generator --all-targets -- -D warnings
Checking chieko-article-generator v0.1.0 (/Volumes/miyake-san-data/projects/chieko/crates/article-generator)
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.27s

$ cargo test -p chieko-article-generator
Running unittests src/lib.rs → 0 passed; 0 failed
Running tests/generator_tests.rs →
test outlines_match_handoff_06_tables ... ok
test article_type_serde_and_from_str_round_trip ... ok
test derives_title_from_first_three_items_and_uses_additional_context ... ok
test empty_vault_articles_match_python_jinja2_byte_for_byte ... ok
test escapes_hostile_yaml_title_and_truncates_multibyte_utf8_safely ... ok
test populated_articles_match_python_jinja2_byte_for_byte ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; finished in 0.00s

$ bash scripts/check-kit-independence.sh
OK: nenhum kit-* depende de chieko-*.
```

Também foi executada localmente uma comparação direta via `.legacy-python/.venv/bin/python` renderizando os 5 templates de `.legacy-python/packages/article-generator/chieko_article_generator/templates.py` com Jinja2 (com itens e vazio) para gerar as referências usadas nos testes de paridade byte a byte.

---

## 5. O que NÃO foi feito / verificado

1. **Integração no workspace/consumidores:** `chieko-article-generator` ainda não foi ligado a `chieko-cli`, `chieko-web`, servidores MCP ou `crates/core` (`MEMORY.md`, `crates/README.md` e `Cargo.toml` raiz não foram alterados por instrução de escopo paralelo).
2. **`minijinja` em runtime:** **não verificado / não utilizado** (crate ausente do cache local offline; substituído por código Rust puro conforme `handoff-06` `D-ag-2`). Se templates editáveis por usuário forem exigidos no futuro, será necessário adicionar `minijinja` online.
3. **Suite completa do workspace (`cargo test --workspace`):** **não executada** (por regra de build isolado com `-p chieko-article-generator` durante trabalho paralelo).
4. **MSRV:** não verificado em versão anterior ao `rustc 1.100.1` instalado.
