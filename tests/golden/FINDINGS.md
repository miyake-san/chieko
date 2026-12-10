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

## FINDING-3 — saída das tabelas CLI (Rich × comfy-table) — dividido em 3a/3b (revisado 2026-12-09)

A redação original dizia que os dois casos tinham "conteúdo equivalente". Reinspecionando as saídas
reais, **só um deles tem**:

### 3a — `knowledge list` com itens → ACEITO por equivalência de conteúdo
Rich usa bordas `━`/`┃`/`│` e título centralizado com padding; `comfy-table` usa `─`/`│`/`┆`. As
**células** (`ID`, `Title`, `Updated` e a linha `00000000 | Nota | 2025-03-09`), o título
(`Knowledge Vault`) e o código de saída são idênticos. O teste ativo
(`cli_commands_match_python_and_keep_documented_rich_differences`) agora compara título + células
extraídas por `table_cells` (antes só exigia que a saída *contivesse* "Knowledge Vault" e "Nota",
o que não pegaria uma coluna trocada ou uma data errada). Byte a byte **não** será igual: aceito, pois
é detalhe de renderizador.

### 3b — `research list` vazio → RESOLVIDO (paridade restaurada)
Legado: `No research sessions found.\n`. `crates/cli` passou a imprimir a mesma mensagem quando não há
sessões, removendo a divergência; o teste ativo em `crates/parity-tests` (`cli_commands_match_python_*`)
agora exige igualdade exata com o caso `cli/research-list`.

O teste de igualdade exata (`cli_table_renderer_is_not_byte_identical_to_rich`) continua `#[ignore = "FINDING-3"]`
para `knowledge list` (documenta a divergência de glifos Rich × comfy-table).

## RE-7 e o corpus (2026-12-09)
O hotfix 0.8 do legado passou a recusar loopback por padrão. Efeito medido no gerador: `mcp/web-search`
passou a devolver `{"error": "Host '127.0.0.1' resolves to the non-public address …"}` e o caso
`stdio/web-search` mudou o texto do erro (`URL scheme '' is not allowed; use http or https.`).
**Decisão:** o gerador liga `CHIEKO_ALLOW_PRIVATE_HOSTS=1` **somente** durante a chamada de
`mcp/web-search` (o caso valida a extração HTML e o contrato da tool, não o SSRF), mantendo-o
`identical`; a recusa padrão ganhou caso próprio, `mcp/web-search-private-blocked`
(`diverges:RE-7`: os dois lados recusam com o mesmo formato `{"error": …}`, o texto difere).
`stdio/web-search` segue `diverges:RE-7` (o Rust ainda difere no texto do erro).
