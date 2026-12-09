# Divergências inesperadas

Estas diferenças foram descobertas pelos testes de paridade. Elas não foram inventadas como saída
esperada; os testes correspondentes permanecem `#[ignore]` até uma decisão explícita de contrato.

## FINDING-1 — Markdown com fontes

- Caso: `markdown/with-summary-tags-sources`.
- Esperado Python: `tests/golden/markdown/with-summary-tags-sources.expected.json` contém somente
  `title`/`url` em cada entrada de `sources` e usa o layout/quoting do `python-frontmatter`.
- Obtido Rust: `chieko-store::markdown::render` inclui `id`, `source_type` e `accessed_at` em cada
  fonte, além do layout determinístico do backend Rust.
- Hipótese: a implementação Rust deliberadamente adotou um formato aditivo para fontes, mas a lista
  de mudanças não possui um ID específico para esta diferença de bytes. Confirmar se o contrato de
  armazenamento deve permanecer byte a byte ou aceitar o formato aditivo antes de remover o ignore.

## FINDING-2 — Markdown mínimo

- Caso: `markdown/without-summary-tags-sources`.
- Esperado Python:

  ```text
  ---
  created_at: '2025-03-09T14:05:59+00:00'
  id: 00000000-0000-4000-8000-000000000301
  sources: []
  tags: []
  title: Nota mínima
  updated_at: '2025-03-09T14:05:59+00:00'
  ---

  Corpo sem metadados opcionais.
  ```

- Obtido Rust:

  ```text
  ---
  created_at: "2025-03-09T14:05:59+00:00"
  id: "00000000-0000-4000-8000-000000000301"
  sources: []
  tags: []
  title: Nota mínima
  updated_at: "2025-03-09T14:05:59+00:00"
  ---

  Corpo sem metadados opcionais.
  ```

- Hipótese: `kit-frontmatter` segue a decisão Rust de quoting conservador e sempre acrescenta
  newline final, enquanto `python-frontmatter` serializa o UUID como escalar YAML e não acrescenta
  newline ao corpo retornado. A diferença é de bytes, não de campos lidos.
