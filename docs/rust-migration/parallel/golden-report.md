# Relatório — tarefa A (golden corpus/parity-tests)

**Data:** 2026-12-09  
**Escopo permitido:** `tests/golden/**`, `scripts/golden/**`, `crates/parity-tests/**`,
`docs/rust-migration/parallel/golden-report.md`  
**Estado:** concluído com dois findings de serialização Markdown aguardando decisão de contrato.

## O que foi feito

- Li `MEMORY.md`, `crates/README.md`, `docs/rust-migration/handoff-09-tests-ci-tooling.md` e
  `docs/rust-migration/CHANGELOG-vs-python.md` antes de editar.
- Preparei `.legacy-python` com `uv sync --frozen`; o lock instalado é `mcp==2.0.0` e Python é
  3.13.15.
- Criei [`scripts/golden/generate.py`](../../../scripts/golden/generate.py), que executa o código
  legado somente leitura com UUIDs/relógio fixos e grava entradas/saídas determinísticas.
- Gereei 17 casos e 37 arquivos em [`tests/golden/`](../../../tests/golden/), incluindo:
  - relatório e resumo: vazio, notas, unicode, RE-12 e muitas fontes;
  - citações APA/plain/estilo desconhecido;
  - Markdown com e sem resumo/tags/fontes;
  - extração HTML com artigo, body, fragmento RE-11 e elementos descartados;
  - chamadas diretas às tools dos cinco servidores MCP.
- Registrei no [`MANIFEST.json`](../../../tests/golden/MANIFEST.json): `HEAD` `01c09c88f24dd657ffc0cc87f2f57b11e29c746f`, SHA-256 do `uv.lock`
  `c9436b963cdb2f773039b0f94e1afec000ec15c3fcee662f5ef5e70e731b8954` e data `2026-12-09`.
- Criei o crate novo [`parity-tests`](../../../crates/parity-tests/) com testes para core, store,
  research, frontmatter, web-fetch e os cinco handlers MCP Rust.
- Documentei a regeneração em [`tests/golden/README.md`](../../../tests/golden/README.md).
- Registrei as diferenças inesperadas em [`FINDINGS.md`](../../../tests/golden/FINDINGS.md):
  quoting/newline do frontmatter mínimo e metadados adicionais nas fontes Markdown.

## Comandos executados e saída resumida

| Comando | Resultado |
|---|---|
| `uv sync --frozen` em `.legacy-python` | Inicialmente bloqueado pelo cache global do sandbox; repetido com permissão adequada e concluído com sucesso, 89 pacotes instalados. |
| `uv run --project .legacy-python python scripts/golden/generate.py` | Sucesso; corpus gerado. |
| Geração novamente + comparação SHA-256 de todos os arquivos | Sucesso; `diff` vazio. |
| `export CARGO_TARGET_DIR=target-golden; cargo fmt -p parity-tests -- --check` | Sucesso. |
| `cargo test -p parity-tests` | Sucesso: 11 passaram, 2 ignorados como findings, 0 falhas. |
| `cargo clippy -p parity-tests --all-targets -- -D warnings` | Sucesso. |
| `cargo test -p parity-tests --test golden -- --ignored` | Falhou deliberadamente nos dois findings; a execução foi usada para capturar as saídas Rust reais. |

## Decisões tomadas

1. O legado permanece somente leitura; o shim MCP existe apenas em memória no gerador para registrar
   os decorators antigos e chamar os closures reais, pois `mcp==2.0.0` não expõe mais
   `Server.list_tools()`/`Server.call_tool()`.
2. UUIDs, timestamps e dados de fixtures são fixos. Porta HTTP e caminhos temporários são
   substituídos por marcadores para preservar reprodutibilidade.
3. `RE-12` e `RE-11` são divergências previstas e seus testes afirmam o comportamento Rust
   documentado. `MCP-8` também é afirmado: o Rust retorna caminho relativo, enquanto o legado retorna
   caminho absoluto.
4. Dependências foram declaradas somente em `crates/parity-tests/Cargo.toml`, com versões explícitas
   para `chrono`, `serde_json`, `tempfile`, `tokio` e `url`; os crates internos, `kit-mcp` e os cinco
   servidores MCP são dependências locais por `path`. Nenhuma dependência foi adicionada ao workspace.
5. O target isolado usado foi `target-golden`; nenhum `Cargo.toml` raiz, crate de produção, `.legacy-python`
   ou arquivo de credencial foi alterado.

## Não feito/verificado

- Não rodei `cargo test --workspace`, nem alterei ou validei CI global; a tarefa exige o teste isolado.
- Não rodei a suíte `pytest` legada; o corpus foi gerado chamando diretamente os módulos/handlers
  necessários.
- Não validei o contrato MCP por transporte stdio real nesta tarefa; os cinco casos são chamadas
  diretas, como solicitado.
- Não resolvi as duas divergências de bytes do Markdown. Os testes correspondentes permanecem
  `#[ignore]`, e não houve alteração nos crates de produção para forçá-los a passar.
- Não fiz `git commit`, `push`, `stash` ou `reset`.

## Pendências

- Decidir se o formato Markdown Rust deve ser byte a byte compatível com `python-frontmatter` ou se o
  formato conservador/aditivo atual é o novo contrato. Depois da decisão, remover os ignores ou
  atualizar formalmente o changelog/fixtures.
- Se a compatibilidade MCP completa for necessária, executar posteriormente um teste de stdio real
  contra o protocolo MCP; isso está fora do escopo permitido desta tarefa.
