# Divergências descobertas pelos testes de paridade

Registro histórico. FINDING-3 está aberto; FINDING-1/2 foram resolvidos como decisões de formato.

## FINDING-1 — fontes no Markdown → RESOLVIDO como **FMT-2**
O Rust grava `id`, `source_type` e `accessed_at` em cada entrada de `sources` (o Python grava só
`title`/`url`). **Decisão (2026-12-09): aceitar o formato aditivo.** O Python ignora os campos a mais
(verificado lendo um arquivo escrito pelo Rust com o `MarkdownStorage` legado).

## FINDING-2 — frontmatter mínimo → RESOLVIDO como **FMT-1**
Aspas duplas, UUID/datas sempre entre aspas e `\n` final no Rust; aspas simples e UUID sem aspas no
Python. **Decisão (2026-12-09): aceitar.** A diferença é só de bytes; o conjunto de campos e os
valores lidos são iguais, e as aspas extras evitam que `yes`/`2025-01-01` sejam reinterpretados por
YAML.

Os dois casos agora são testados por **equivalência semântica**
(`crates/parity-tests/tests/golden.rs::assert_markdown_equivalent`), não por bytes. No manifest eles
aparecem como `diverges:FMT-1` e `diverges:FMT-1,FMT-2`. Detalhes em
`docs/rust-migration/CHANGELOG-vs-python.md`.

## FINDING-3 — tabelas CLI usam renderizadores diferentes — ABERTO
Para `knowledge list` com um item e `research list` vazio, o legado usa Rich (bordas `━`/`┃`, título
centralizado ou mensagem amarela) e o Rust usa `comfy-table`/tabela vazia (bordas `─`/`│`). O
conteúdo e o código de saída são equivalentes, mas a saída não é byte a byte. O teste exato está ignorado como
`#[ignore = "FINDING-3"]`; os testes ativos verificam os comandos, o código e o conteúdo essencial.
