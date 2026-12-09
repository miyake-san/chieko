# Passo a passo — Verificações pendentes dos Spikes (clientes MCP reais + YAML)

> **Objetivo:** fechar o único item em aberto de [`spikes-report.md`](parallel/spikes-report.md)
> (comportamento de clientes MCP reais para a [ADR-012](../adr/ADR-012-binary-topology-and-mcp-transport.md))
> e, se quiser, re-executar o teste longo de profundidade YAML (ADR-011).

---

## 1. Compilar os binários do spike (`kit_server` e `rmcp_server`)

Os dois binários expõem exatamente as mesmas 2 tools (`echo` somente-leitura e `wipe` mutante) sobre `stdio`.

```bash
cd /Volumes/miyake-san-data/projects/chieko
export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-spikes
cargo build -p chieko-spikes --bins
```

Confira que os dois executáveis existem:

```bash
ls -lh target-spikes/debug/kit_server target-spikes/debug/rmcp_server
```

---

## 2. Criar wrappers que gravam os frames JSON-RPC (`stdin` / `stdout` / `stderr`)

Os clientes MCP raramente mostram o JSON-RPC bruto na interface. Este wrapper temporário usa `tee`
para registrar exatamente o que o cliente enviou (`*.in.log`) e o que o servidor devolveu (`*.out.log`, `*.err.log`):

```bash
mkdir -p /tmp/chieko-mcp-probe

cat <<'EOF' > /tmp/chieko-mcp-probe/wrap.sh
#!/bin/sh
NAME="$1"
BIN="$2"
LOGDIR="/tmp/chieko-mcp-probe"
exec 2>>"${LOGDIR}/${NAME}.err.log"
tee -a "${LOGDIR}/${NAME}.in.log" | "$BIN" | tee -a "${LOGDIR}/${NAME}.out.log"
EOF
chmod +x /tmp/chieko-mcp-probe/wrap.sh
```

> Ao trocar de cliente ou servidor, apague os logs antigos (`rm -f /tmp/chieko-mcp-probe/*.log`) ou mude o primeiro argumento (`claude-code-kit`, `claude-code-rmcp`, `copilot-kit`, etc.).

---

## 3. Registrar e testar em cada cliente MCP

Em cada cliente, faça o mesmo roteiro manual:
1. Reinicie/recarregue o cliente (ou o servidor MCP na UI).
2. Peça ao agente/chat para **listar as tools** e chamar **`echo` com `{"text": "oi"}`**.
3. Encerre a sessão/janela e salve os logs.

### 3.1 Claude Code (`.mcp.json` temporário na raiz ou via CLI)

```json
{
  "mcpServers": {
    "spike-kit": {
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "claude-code-kit",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/kit_server"
      ]
    },
    "spike-rmcp": {
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "claude-code-rmcp",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/rmcp_server"
      ]
    }
  }
}
```

### 3.2 Claude Desktop (`~/Library/Application Support/Claude/claude_desktop_config.json`)

Adicione dentro de `"mcpServers"` (backup do arquivo antes):

```json
"spike-kit": {
  "command": "/tmp/chieko-mcp-probe/wrap.sh",
  "args": [
    "claude-desktop-kit",
    "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/kit_server"
  ]
},
"spike-rmcp": {
  "command": "/tmp/chieko-mcp-probe/wrap.sh",
  "args": [
    "claude-desktop-rmcp",
    "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/rmcp_server"
  ]
}
```

### 3.3 VS Code / GitHub Copilot (`.vscode/mcp.json` ou `.vscode/settings.json`)

Em `.vscode/mcp.json` (temporário):

```json
{
  "servers": {
    "spike-kit": {
      "type": "stdio",
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "copilot-kit",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/kit_server"
      ]
    },
    "spike-rmcp": {
      "type": "stdio",
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "copilot-rmcp",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/rmcp_server"
      ]
    }
  }
}
```

*(Se sua versão do VS Code usar `settings.json`, o bloco é o de `github.copilot.chat.mcp.servers` conforme o `README.md`.)*

### 3.4 Cursor (`.cursor/mcp.json` temporário)

```json
{
  "mcpServers": {
    "spike-kit": {
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "cursor-kit",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/kit_server"
      ]
    },
    "spike-rmcp": {
      "command": "/tmp/chieko-mcp-probe/wrap.sh",
      "args": [
        "cursor-rmcp",
        "/Volumes/miyake-san-data/projects/chieko/target-spikes/debug/rmcp_server"
      ]
    }
  }
}
```

---

## 4. Inspecionar os logs capturados

Rode para cada par `<nome>`:

```bash
for f in /tmp/chieko-mcp-probe/*.in.log; do
  echo "=== $f ==="
  head -n 10 "$f"
done
```

E confira o que responder para cada cliente:

1. **Sonda inicial:** a primeira linha de `*.in.log` é `server/discover` ou `initialize`?
2. **Negociação de versão:** qual `protocolVersion` veio no `initialize` ou em `_meta["io.modelcontextprotocol/protocolVersion"]`?
3. **Campos extras:** mandou `roots`, `sampling`, `notifications/*`, `ping` ou `logging/setLevel`?
4. **Sucesso ponta a ponta:**
   - `kit_server`: conectou, listou `echo`/`wipe`, executou `echo` e encerrou limpo (veja `*.err.log`)?
   - `rmcp_server`: idem? Se algum dos dois falhou, copie a linha exata de `*.out.log` / `*.err.log`.

---

## 5. (Opcional) Validar um servidor real do Chieko no cliente escolhido

Depois de validar os servidores do spike, aponte um cliente para `chieko-knowledge-server` usando um vault e DB temporários para não sujar seu vault real:

```bash
cargo build -p chieko-mcp-knowledge
```

Configure `env` no cliente com:
- `CHIEKO_VAULT_PATH=/tmp/chieko-smoke-vault`
- `CHIEKO_DB_PATH=/tmp/chieko-smoke.db`

E teste `add_knowledge` + `search_knowledge`.

---

## 6. (Opcional) Re-rodar a suíte completa de profundidade YAML

Na última execução de `yaml_spike`, `record_extreme_nesting_outcomes` foi pulado (leva ~5 min por testar 100.000 níveis de aninhamento, mas já gerou `target-spikes/yaml-depth.md` na execução anterior). Para rodar tudo de uma vez:

```bash
cd /Volumes/miyake-san-data/projects/chieko
export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-spikes
cargo test -p chieko-spikes
```

---

## 7. Limpeza e atualização do relatório

1. **Remova os arquivos temporários** (não deixe `.mcp.json`, `.vscode/mcp.json` ou `.cursor/mcp.json` de spike na árvore do repo):

```bash
rm -rf /tmp/chieko-mcp-probe /tmp/chieko-smoke-vault /tmp/chieko-smoke.db
```

2. **Atualize [`docs/rust-migration/parallel/spikes-report.md`](parallel/spikes-report.md)** (§5) preenchendo a tabela abaixo com o que você observou:

```markdown
| Cliente | Versão do cliente | Primeira mensagem (`discover` vs `initialize`) | `protocolVersion` enviado | `kit_server` | `rmcp_server` | Observações |
|---|---|---|---|---|---|---|
| Claude Code | | | | | | |
| Claude Desktop | | | | | | |
| GitHub Copilot (VS Code) | | | | | | |
| Cursor | | | | | | |
```

3. Com base nisso, decida na **ADR-012** entre manter `kit-mcp` (Alternativa C) ou migrar para `rmcp` (Alternativa B) e mova `ADR-011` / `ADR-012` para `Accepted` quando os itens de migração (ex.: escape em `kit-frontmatter`) estiverem fechados.
