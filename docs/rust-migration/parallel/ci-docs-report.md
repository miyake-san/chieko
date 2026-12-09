# T-B — Limpeza de CI e docs (caminhos do legado)

Data: 2026-12-09. Escopo: `.github/workflows/ci.yml`, `.pre-commit-config.yaml`, `CONTRIBUTING.md`,
`ARCHITECTURE.md`, `ROADMAP.md`, `.github/copilot-instructions.md`, `README.md` (só caminhos e o aviso de
migração). Nenhum commit/push/stash/reset foi feito. Nada em `.legacy-python/`, `crates/`,
`rust.yml`, `AGENTS.md`, `docs/adr/**` ou `MEMORY.md` foi editado.

## Arquivos alterados

| Arquivo | O que mudou |
|---|---|
| `.github/workflows/ci.yml` | Todo passo Python ganhou `working-directory: .legacy-python`; `uv sync` agora usa `--frozen`; novo passo "MCP tool budget" (ver decisões). Nomes dos jobs mantidos (Test / Lint & Format / Type Check). Sem jobs Rust. |
| `.pre-commit-config.yaml` | `ruff` e `ruff-format`: `files: ^\.legacy-python/`. `mypy`: `files: ^\.legacy-python/(packages\|mcp\|apps)/` + `args: [--ignore-missing-imports, --config-file=.legacy-python/pyproject.toml]`. Hooks genéricos (`pre-commit-hooks`) intocados. Nenhum hook novo. |
| `CONTRIBUTING.md` | Seção "Migração em andamento", comandos Python dentro de `.legacy-python/`, bloco de comandos Rust (copiados de `rust.yml`), estrutura de diretórios e caminhos de "Adding a New MCP Server/Package" com prefixo `.legacy-python/`. |
| `ARCHITECTURE.md` | Seção "Migração em andamento"; títulos `### .legacy-python/packages/...`; nota sob "Layer Architecture". |
| `ROADMAP.md` | Só o parágrafo de migração (o arquivo não citava caminhos antigos). |
| `.github/copilot-instructions.md` | Parágrafo de migração, árvore de diretórios com prefixo, caminhos de testes, comandos de execução local (Python em `.legacy-python/`, `cargo test` para Rust). |
| `README.md` | Já tinha aviso de migração (parcial). Reescrevi o aviso (dizia "ainda não há código Rust", o que é falso: existe `crates/`), `crates/` deixou de ser "(futuro)", árvore do legado ficou relativa a `.legacy-python/`, `cd .legacy-python` antes dos comandos `uv`, configs de Copilot/Claude Desktop apontam para `.legacy-python`, link `examples/` trocado por `.legacy-python/examples/` + `examples/copilot/` + `crates/`. |

## Comandos executados e resultado

Todos a partir da raiz, com `uv run --offline --frozen --directory /Volumes/miyake-san-data/projects/chieko/.legacy-python ...`
(equivale a `working-directory: .legacy-python`; usa o `.venv` já existente no legado). Executados fora do sandbox
porque o `uv` precisa acessar seu cache.

| # | Comando (dentro de `.legacy-python/`) | Resultado |
|---|---|---|
| 1 | `uv run pytest --version` | pytest 9.1.1 |
| 2 | `uv run pytest tests/ -v --tb=short -q` (passo "Run tests" do CI) | **PASSA**: 64 passed em 1,26 s; cobertura total 93% (HTML escrito em `.legacy-python/htmlcov`, ignorado pelo git; `git status --short .legacy-python` ficou vazio). |
| 3 | `uv run pytest tests/integration/test_mcp_tool_budget.py -v --tb=short --no-cov` | **PASSA**: 6 passed (descoberta de servidores + 5 servidores dentro do orçamento). |
| 4 | `uv run ruff check .` | **FALHA (pré-existente)**: 50 erros (30 I001, 11 F401, 3 SIM117, 2 E501, 2 UP042, 1 UP035, 1 UP043); 46 corrigíveis com `--fix`. Inclui `examples/`, `tests/`, `packages/`, `apps/`, `mcp/`. Aviso: regras ANN101/ANN102 removidas do ruff. |
| 5 | `uv run ruff format --check .` | **FALHA (pré-existente)**: 27 arquivos seriam reformatados, 27 já formatados. |
| 6 | `uv run mypy packages/ mcp/ apps/ --ignore-missing-imports` | **FALHA (pré-existente)**: 63 erros em 12 arquivos (37 verificados). Principais causas: `Server.list_tools`/`call_tool` inexistentes e `Tool(inputSchema=...)` inválido (consistente com o `mcp==2.0.0` do lock, ver MEMORY §2 item 8), `dict`/`tuple`/`Pattern` sem argumentos de tipo (strict), `storage.py` com `object` não iterável, `Optional` atribuído a variável não-Optional nos servidores knowledge/research. |
| 7 | `uv sync --frozen --offline --all-packages --dev --dry-run --directory .legacy-python` | "Checked 89 packages… Would make no changes" (o `uv sync` real do CI não foi executado: precisa de rede e alteraria o `.venv`). |
| 8 | `uv run python -c "import yaml...; yaml.safe_load(...)"` em `ci.yml` e `.pre-commit-config.yaml` (executado duas vezes, antes e depois das edições finais) | **YAML válido** nos dois. |
| 9 | `uv run pre-commit validate-config .pre-commit-config.yaml` | Sem saída, exit 0 (config válida segundo o schema do pre-commit). |
| 10 | `which chieko-knowledge-server` / `chieko` via `shutil.which` no venv do legado | Ambos existem em `.legacy-python/.venv/bin/` (confirma que `uv --directory .legacy-python run chieko-...` resolve os entrypoints). Os servidores não foram iniciados. |
| 11 | `grep` de caminhos antigos soltos nos arquivos do escopo | Ver "Exceções" abaixo. |

Conclusão sobre o legado: **testes (64) e orçamento de tools passam; ruff check, ruff format e mypy falham de forma
pré-existente**. Portanto, no GitHub, os jobs `Lint & Format` e `Type Check` continuarão vermelhos depois desta
correção de caminhos, enquanto `Test` deve ficar verde (não verificado no GitHub). Não corrigi o código legado.

## Exceções do grep (ocorrências sem o prefixo `.legacy-python/`, todas justificadas)

- `ci.yml` (`pytest tests/`, `mypy packages/ mcp/ apps/`) e `CONTRIBUTING.md`/`README.md` (`uv run mypy packages/ mcp/ apps/`,
  `uv run pytest tests/...`): caminhos relativos ao diretório de trabalho, que é `.legacy-python/` (explícito em
  `working-directory` no CI e em "cd .legacy-python" / texto introdutório nos docs).
- `README.md` linhas 50-69: árvore do legado, cabeçalho agora `.legacy-python/` (itens relativos a ele).
- `ARCHITECTURE.md` linha 59: caixa ASCII do diagrama de camadas (`apps/cli`, `apps/web`); mantida sem prefixo para não
  desalinhar a caixa; a nota logo acima do diagrama diz que `packages/`, `mcp/`, `apps/` são relativos a `.legacy-python/`.
- `CONTRIBUTING.md` 204/224: `pyproject.toml` de um *novo* pacote dentro de `.legacy-python/mcp/my-server/` ou `.../packages/...`.
- `tests/golden/` e `examples/copilot/`: existem de fato na raiz (conferido com `ls`); não são legado.

Fora do escopo, mas relacionado: `examples/copilot/README.md` ainda usa `"--directory", "${workspaceFolder}"` para
`chieko-*-server`; com o legado movido isso precisa de `${workspaceFolder}/.legacy-python`. Não editei (fora do escopo).

## Decisões

1. **Passo "MCP tool budget" separado** no job `test`: o pedido o listou como comando do CI. Ele já roda dentro do
   `pytest tests/`, então é redundante (só dá um sinal nomeado, com `--no-cov` para não regerar cobertura). Se
   preferirem "mesmos passos", é só apagar esse passo.
2. **`working-directory` por passo** (e não `defaults.run`), para ficar explícito e grepável. `uses:` não aceita
   `working-directory`, então `checkout`, `setup-uv` e `codecov-action` ficaram sem.
3. **`uv sync --frozen --all-packages --dev`**: acrescentei `--frozen` conforme pedido, mantendo `--all-packages --dev`.
4. **Codecov**: o `addopts` do legado só gera `term-missing` e HTML (sem `coverage.xml`), logo o upload provavelmente não
   encontra relatório; já era assim antes (`fail_ci_if_error: false`). Não alterei.
5. **Pre-commit/ruff**: não usei `--config`, porque no ruff os globs de `per-file-ignores` do `pyproject.toml` seriam resolvidos
   a partir do diretório atual e quebrariam; a descoberta hierárquica já acha `.legacy-python/pyproject.toml`
   (comportamento do ruff lido de memória/documentação, **não verificado** com o hook real).
6. **Pre-commit/mypy**: acrescentei `--ignore-missing-imports` para igualar o CI e `--config-file` para que o `strict`
   do legado seja usado. O hook `types-all` em `additional_dependencies` já existia; não mexi.
7. `README.md`: embora o escopo diga "somente referências a caminhos", corrigi também a afirmação falsa "ainda não há
   código Rust" e o "(futuro)" de `crates/`, por serem referências desatualizadas a caminhos/estado.
8. `README.md` (config do Copilot): usei `--directory .legacy-python` relativo, o que assume que o cwd do cliente é a
   raiz do repositório; no Claude Desktop usei caminho absoluto `/path/to/chieko/.legacy-python`.
9. Não alterei links de badge (`ci.yml`) nem textos do Roadmap além do parágrafo de migração.

## NÃO feito / NÃO verificado

- **GitHub Actions não foi executado** (sem acesso/rede): `ci.yml` só foi validado como YAML; semântica de
  `working-directory`, `setup-uv@v4` e `uv sync --frozen` no runner é **não verificado**.
- **pre-commit não foi executado** (precisa clonar os repositórios dos hooks via rede): só `validate-config` e YAML. O
  comportamento dos hooks sobre `.legacy-python/` é **não verificado**.
- `uv sync` real não foi rodado (apenas `--dry-run` offline).
- Instruções novas no CONTRIBUTING (`uv run pre-commit install` dentro de `.legacy-python/`, execução dos comandos
  `cargo` listados) **não foram executadas**; os comandos `cargo` foram copiados de `rust.yml`.
- Nenhum erro de lint/format/tipos do legado foi corrigido (fora do escopo, só reportado).
- Links relativos dos docs não foram validados por ferramenta (conferi só a existência de `crates/README.md`,
  `docs/rust-migration/00-iniciar-migracao-rust.md`, `MEMORY.md`, `rust-toolchain.toml`, `tests/golden`, `examples/copilot`).
