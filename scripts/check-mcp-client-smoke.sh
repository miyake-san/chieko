#!/usr/bin/env bash
# Smoke test stdio dual-era (ADR-012) para os 6 servidores MCP do Chieko.
# Envia: server/discover (2026-07-28) -> initialize (2025-11-25) -> notifications/initialized -> tools/list
# Valida stdout 100% JSON-RPC 2.0, suporte às duas eras, serverInfo, orçamento <= 20 tools e ausência de $schema.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET_DIR="$REPO_ROOT/target/debug"

MCP_BINARIES=(
  "chieko-knowledge-server"
  "chieko-research-server"
  "chieko-web-search-server"
  "chieko-filesystem-server"
  "chieko-obsidian-server"
  "chieko-harness-server"
)

usage() {
  cat <<'EOF'
Uso: scripts/check-mcp-client-smoke.sh [OPÇÕES]

Executa smoke test stdio dual-era nos 6 servidores MCP do workspace:
  - chieko-knowledge-server
  - chieko-research-server
  - chieko-web-search-server
  - chieko-filesystem-server
  - chieko-obsidian-server
  - chieko-harness-server

Fluxo enviado via stdin (em diretório temporário isolado, limpo via trap):
  1. server/discover (protocolVersion 2026-07-28 em _meta)
  2. initialize (protocolVersion 2025-11-25)
  3. notifications/initialized
  4. tools/list

Verificações:
  - Código de saída 0 ao fechar stdin (EOF limpo).
  - 100% das linhas em stdout são JSON-RPC 2.0 válidos (exatamente 3 respostas).
  - server/discover devolve resultType="complete" e lista 2026-07-28 e 2025-11-25.
  - initialize ecoa protocolVersion="2025-11-25" e serverInfo.name não vazio.
  - tools/list devolve entre 1 e 20 tools (ADR-001/ADR-012 R6), sem $schema (R9).

Opções:
  --target-dir <dir>   Diretório contendo os 6 binários MCP compilados.
                       Padrão: target/debug (relativo à raiz do repositório).
  -h, --help           Exibe esta ajuda e sai.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target-dir)
      if [[ $# -lt 2 ]]; then
        echo "ERRO: --target-dir exige um argumento." >&2
        exit 2
      fi
      TARGET_DIR="$2"
      shift 2
      ;;
    --target-dir=*)
      TARGET_DIR="${1#*=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "ERRO: opção desconhecida: $1" >&2
      echo "Use --help para ver as opções suportadas." >&2
      exit 2
      ;;
  esac
done

if [[ "$TARGET_DIR" != /* ]]; then
  TARGET_DIR="$REPO_ROOT/$TARGET_DIR"
fi

if ! command -v jq >/dev/null 2>&1; then
  echo "ERRO: 'jq' é obrigatório para validar as respostas JSON-RPC." >&2
  exit 1
fi

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/chieko-mcp-smoke.XXXXXX")"
cleanup() {
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT INT TERM

PAYLOAD_FILE="$TMP_ROOT/payload.jsonl"
cat <<'EOF' > "$PAYLOAD_FILE"
{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":{"name":"chieko-smoke","version":"0.1.0"}}}}
{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"chieko-smoke","version":"0.1.0"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}
EOF

TIMEOUT_CMD=()
if command -v timeout >/dev/null 2>&1; then
  TIMEOUT_CMD=(timeout 15)
fi

run_smoke_for_binary() {
  local bin_name="$1"
  local bin_path="$TARGET_DIR/$bin_name"

  if [[ ! -x "$bin_path" ]]; then
    echo "FALHA [$bin_name]: binário ausente ou sem permissão de execução em $bin_path" >&2
    return 1
  fi

  local server_dir="$TMP_ROOT/$bin_name"
  local stdout_file="$server_dir/stdout.log"
  local stderr_file="$server_dir/stderr.log"
  mkdir -p "$server_dir/vault" "$server_dir/obsidian"

  local status=0
  env \
    CHIEKO_VAULT_PATH="$server_dir/vault" \
    CHIEKO_DB_PATH="$server_dir/chieko.db" \
    CHIEKO_OBSIDIAN_VAULT_PATH="$server_dir/obsidian" \
    ${TIMEOUT_CMD[@]+"${TIMEOUT_CMD[@]}"} \
    "$bin_path" < "$PAYLOAD_FILE" > "$stdout_file" 2> "$stderr_file" || status=$?

  if [[ "$status" -ne 0 ]]; then
    echo "FALHA [$bin_name]: processo terminou com código $status" >&2
    if [[ -s "$stderr_file" ]]; then
      echo "--- stderr ($bin_name) ---" >&2
      cat "$stderr_file" >&2
    fi
    return 1
  fi

  local line_count=0
  local line
  while IFS= read -r line || [[ -n "$line" ]]; do
    line_count=$((line_count + 1))
    if ! printf '%s\n' "$line" | jq -e 'type == "object" and .jsonrpc == "2.0"' >/dev/null 2>&1; then
      echo "FALHA [$bin_name]: linha $line_count de stdout não é JSON-RPC 2.0 válido: $line" >&2
      return 1
    fi
  done < "$stdout_file"

  if [[ "$line_count" -ne 3 ]]; then
    echo "FALHA [$bin_name]: esperadas 3 linhas JSON-RPC em stdout, recebidas $line_count" >&2
    echo "--- stdout ($bin_name) ---" >&2
    cat "$stdout_file" >&2
    return 1
  fi

  local r1 r2 r3
  r1="$(sed -n '1p' "$stdout_file")"
  r2="$(sed -n '2p' "$stdout_file")"
  r3="$(sed -n '3p' "$stdout_file")"

  # 1. server/discover (2026-07-28)
  if ! printf '%s\n' "$r1" | jq -e '
    .id == 1
    and (.error == null)
    and (.result.resultType == "complete")
    and ((.result.supportedVersions | type) == "array")
    and ((.result.supportedVersions | index("2026-07-28")) != null)
    and ((.result.supportedVersions | index("2025-11-25")) != null)
  ' >/dev/null 2>&1; then
    echo "FALHA [$bin_name]: resposta server/discover inválida: $r1" >&2
    return 1
  fi

  # 2. initialize (2025-11-25)
  if ! printf '%s\n' "$r2" | jq -e '
    .id == 2
    and (.error == null)
    and (.result.protocolVersion == "2025-11-25")
    and ((.result.serverInfo.name | type) == "string")
    and ((.result.serverInfo.name | length) > 0)
  ' >/dev/null 2>&1; then
    echo "FALHA [$bin_name]: resposta initialize inválida: $r2" >&2
    return 1
  fi

  # 3. tools/list (budget <= 20 e sem $schema)
  if ! printf '%s\n' "$r3" | jq -e '
    .id == 3
    and (.error == null)
    and ((.result.tools | type) == "array")
    and ((.result.tools | length) >= 1)
    and ((.result.tools | length) <= 20)
    and (all(.result.tools[]; (.name | type) == "string" and (.inputSchema | type) == "object" and ((.inputSchema | has("$schema")) | not)))
  ' >/dev/null 2>&1; then
    echo "FALHA [$bin_name]: resposta tools/list inválida: $r3" >&2
    return 1
  fi

  local server_info_name tool_count
  server_info_name="$(printf '%s\n' "$r2" | jq -r '.result.serverInfo.name')"
  tool_count="$(printf '%s\n' "$r3" | jq -r '.result.tools | length')"
  printf 'OK   %-26s serverInfo=%s tools=%s (discover 2026-07-28 + init 2025-11-25)\n' \
    "$bin_name" "$server_info_name" "$tool_count"
}

failures=0
for bin in "${MCP_BINARIES[@]}"; do
  if ! run_smoke_for_binary "$bin"; then
    failures=$((failures + 1))
  fi
done

if [[ "$failures" -ne 0 ]]; then
  echo "ERRO: $failures de ${#MCP_BINARIES[@]} servidor(es) MCP falharam no smoke stdio." >&2
  exit 1
fi

echo "OK: todos os ${#MCP_BINARIES[@]} servidores MCP passaram no smoke stdio dual-era."
