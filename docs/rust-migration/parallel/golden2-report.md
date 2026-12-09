# Relatório — tarefa T-C (golden2)

**Data:** 2026-12-09
**Escopo:** `tests/golden/**`, `scripts/golden/**`, `crates/parity-tests/**` e este relatório.
**HEAD fixado no manifesto:** `147cac838d11a7808dfc24edc777acbde89ffe6a`
**Estado:** concluído; sem commit, push, stash ou reset feitos por esta tarefa.

## O que foi feito

- Ampliei [`scripts/golden/generate.py`](../../../scripts/golden/generate.py) para executar o código
  Python legado real com UUIDs e relógio fixos, sem editar `.legacy-python`.
- Mantive o shim em memória para `mcp==2.0.0`; ele registra os decorators antigos e chama os
  handlers reais, pois essa versão do pacote não expõe `Server.list_tools`/`call_tool`.
- Registrei no `MANIFEST.json` o `git rev-parse HEAD`, o SHA-256 de `.legacy-python/uv.lock`, a data
  preservada `2026-12-09` e 48 casos com seus arquivos de entrada/saída.
- Adicionei os casos solicitados:
  - FTS normal e hostil (`C++`, hífen, aspas abertas e `AND`), comparando consultas normais como
    conjunto de IDs e afirmando `KB-1`/`KB-2` onde o contrato diverge;
  - criação, listagem, merge e exclusão de tags, incluindo tags somente em uso (`KB-7`/`KB-8`);
  - sessões com `add_source`, `add_note`, `complete`, listagem, update inexistente (`RE-5`) e
    status inválido (`RE-4`);
  - CLI Click para knowledge add/search/list e research new/list/report, com código de saída,
    markup Rich, wrapping e sessão ausente (`CLI-1`/`CLI-2`/`CLI-3`);
  - as seis rotas FastAPI, além dos casos hostis/validação (`WEB-3`/`WEB-4`);
  - `tools/list` dos cinco servidores, comparando nome, descrição e `inputSchema`;
  - stdio real dos cinco binários: `initialize` → `tools/list` → `tools/call`. O caso web-search usa
    URL inválida determinística para não depender de rede local.
- Adicionei os testes correspondentes no crate `parity-tests`, incluindo chamadas diretas às APIs
  Rust, normalização explícita apenas de IDs/relógio onde necessário e subprocessos MCP reais.
- Atualizei [`tests/golden/README.md`](../../../tests/golden/README.md) com a regeneração e o build
  isolado dos binários. Registrei a divergência não prevista de renderização de tabelas em
  [`FINDINGS.md`](../../../tests/golden/FINDINGS.md) como `FINDING-3`; seu único teste exato é
  ignorado com esse identificador.

## Contagem do corpus

Os 31 casos novos desta tarefa são **15 identical** e **16 divergences**. O corpus completo tem 48
casos: **27 identical** e **21 divergences**.

| Área | Total | Identical | Diverges | IDs previstos |
|---|---:|---:|---:|---|
| search | 6 | 0 | 6 | KB-1, KB-2 |
| tags | 3 | 1 | 2 | KB-7, KB-8 |
| sessions | 3 | 1 | 2 | RE-4, RE-5 |
| cli | 6 | 3 | 3 | CLI-1, CLI-2, CLI-3 |
| web | 3 | 1 | 2 | WEB-3, WEB-4 |
| tools-list | 5 | 5 | 0 | — |
| stdio | 5 | 4 | 1 | RE-7 |

O restante do corpus inicial foi preservado. O único finding aberto é `FINDING-3`: as tabelas Rich
do Python e comfy-table do Rust têm glifos/layout diferentes, embora carreguem o mesmo conteúdo e
retornem código de sucesso. Não houve outra divergência inesperada.

## Comandos executados e saída resumida

| Comando | Resultado |
|---|---|
| `uv sync --frozen` em `.legacy-python` | Sucesso; `Checked 89 packages`. |
| `uv run --project .legacy-python python scripts/golden/generate.py` | Sucesso; corpus de 48 casos gerado. |
| Duas gerações consecutivas + comparação SHA-256 de `tests/golden/**` | Sucesso; diff vazio no HEAD fixado acima. |
| `export CARGO_TARGET_DIR=target-golden2; cargo build -p chieko-mcp-knowledge -p chieko-mcp-research -p chieko-mcp-web-search -p chieko-mcp-filesystem -p chieko-mcp-obsidian` | Sucesso; cinco binários MCP compilados. |
| `export CARGO_TARGET_DIR=target-golden2; CHIEKO_GOLDEN_TARGET_DIR=target-golden2 cargo test -p parity-tests` | Sucesso: 21 passaram, 1 ignorado (`FINDING-3`), 0 falharam. |
| `cargo fmt -p parity-tests -- --check` | Sucesso. |
| `cargo clippy -p parity-tests --all-targets -- -D warnings` | Sucesso. |

## Não feito/verificado

- Não rodei `cargo test --workspace`; a validação foi deliberadamente isolada em `parity-tests`.
- Não rodei a suíte completa `pytest` do legado; os casos desta tarefa chamam diretamente Click,
  FastAPI/TestClient, SQLite e handlers MCP reais necessários ao corpus.
- O caso stdio testa o transporte JSON por linhas e o handshake legacy implementado pelos binários;
  não é uma sessão com Claude Desktop/Copilot nem uma validação da revisão MCP moderna.
- Não alterei crates de produção, `crates/kit/mcp`, `.legacy-python`, `MEMORY.md` ou o Cargo.toml
  da raiz. Nenhum arquivo de credencial foi lido ou impresso.

## Decisões e pendências

1. As divergências listadas no changelog continuam sendo expectativas de contrato; o teste não altera
   produção para fazer o corpus passar.
2. A ordem de resultados FTS não é comparada (`KB-2`); os IDs são comparados como conjunto. Entradas
   hostis verificam que o Rust sanitiza a consulta enquanto o Python lança `OperationalError`.
3. `tools/list` compara somente os três campos pedidos (`name`, `description`, `inputSchema`),
   enquanto o teste stdio também confirma que o resultado MCP contém a resposta de `tools/call`.
4. Pendente para uma decisão futura: alinhar o renderer CLI se compatibilidade byte a byte com Rich
   for necessária (`FINDING-3`).
