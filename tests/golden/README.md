# Golden corpus da migração Python → Rust

Este diretório contém saídas reais do código em `.legacy-python/`. O legado é somente leitura e o
`MANIFEST.json` fixa o `git rev-parse HEAD`, o SHA-256 de `.legacy-python/uv.lock`, a data de geração e
o contrato de cada caso.

## Regenerar

Na raiz do repositório:

```bash
cd .legacy-python
uv sync --frozen
cd ..
uv run --project .legacy-python python scripts/golden/generate.py
```

O gerador fixa UUIDs e o relógio em `2025-03-09T14:05:59+00:00`. Portas HTTP e diretórios temporários
usados apenas pelo caso MCP são substituídos por marcadores (`<LOCAL_WEB_SERVER>` e `<VAULT>`), para que
duas execuções não dependam do sistema de arquivos local. As chamadas MCP são feitas diretamente nos
handlers Python reais; um shim em memória registra os decorators antigos, pois o lock atual instala
`mcp==2.0.0`, cuja API de decorators não existe mais. O shim não altera `.legacy-python/`.

Além do corpus inicial, há casos reais para FTS hostil/normal (`search/`), CRUD de tags (`tags/`),
mutações de sessões (`sessions/`), os comandos Click (`cli/`), as seis rotas FastAPI e validações
(`web/`), o snapshot de `tools/list` dos cinco servidores (`tools-list/`) e o handshake legacy
`initialize` → `tools/list` → `tools/call` dos binários Rust (`stdio/`). O caso stdio do servidor
web-search usa uma URL inválida determinística; ele verifica que a chamada chega ao binário e devolve
erro MCP, sem depender de rede.

Verifique a reprodutibilidade com:

```bash
uv run --project .legacy-python python scripts/golden/generate.py
git diff --exit-code -- tests/golden
```

Nota (hotfix RE-7 do legado): o gerador liga `CHIEKO_ALLOW_PRIVATE_HOSTS=1` só na chamada de
`mcp/web-search` (fixture em `127.0.0.1`); `mcp/web-search-private-blocked` cobre a recusa padrão.
Se `CHIEKO_GOLDEN_TARGET_DIR` não for definido, o teste stdio usa binários de `target-golden2`
(podem estar defasados): compile e aponte para o seu target.

O campo `generated_at` existente é preservado para que regenerações posteriores continuem byte a byte
reprodutíveis; altere-o conscientemente apenas ao iniciar uma nova versão do corpus.

## Paridade Rust

```bash
export CARGO_TARGET_DIR=target-golden
cargo test -p parity-tests
cargo fmt -p parity-tests
cargo clippy -p parity-tests --all-targets -- -D warnings
```

Para executar também os cinco binários MCP reais antes dos testes, compile-os no mesmo target isolado
e informe o diretório ao teste:

```bash
export CARGO_TARGET_DIR=target-golden2
cargo build -p chieko-mcp-knowledge -p chieko-mcp-research -p chieko-mcp-web-search -p chieko-mcp-filesystem -p chieko-mcp-obsidian
CHIEKO_GOLDEN_TARGET_DIR=target-golden2 cargo test -p parity-tests
```

Casos `identical` comparam a representação Rust com a saída Python. Casos `diverges:<ID>` afirmam o
comportamento Rust descrito em `docs/rust-migration/CHANGELOG-vs-python.md`. Divergências inesperadas
ficam em `FINDINGS.md` e têm teste ignorado com o identificador do finding, nunca uma expectativa Python
alterada à mão.
