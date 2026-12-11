#!/usr/bin/env bash
# Gate único local de verificação do workspace Rust após ondas paralelas.
# Uso: scripts/verify-workspace.sh [--locked] [--skip-network-loopback] [--with-mcp-smoke] [--dry-run]
set -euo pipefail

cd "$(dirname "$0")/.."

LOCKED=0
SKIP_LOOPBACK=0
WITH_MCP_SMOKE=0
DRY_RUN=0

SECRET_PATTERN='(^|[^A-Za-z0-9_])(sk-[A-Za-z0-9]|AIza[0-9A-Za-z_-]|nvapi-[A-Za-z0-9]|xai-[A-Za-z0-9])|\?key=|x-api-key"?[[:space:]]*:[[:space:]]*"?[A-Za-z0-9_-]{8,}'

usage() {
  cat <<'EOF'
Uso: scripts/verify-workspace.sh [OPÇÕES]

Executa o gate completo de validação local do workspace Rust:
  1. cargo fmt --all --check
  2. scripts/check-kit-independence.sh
  3. Verificação anti-vazamento de segredos em fixtures de teste
  4. cargo clippy --workspace --all-targets [--locked] -- -D warnings
  5. cargo build --bins [--locked]
  6. (opcional, --with-mcp-smoke) scripts/check-mcp-client-smoke.sh --target-dir target/debug
  7. CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace [--locked]

Opções:
  --locked                  Repassa --locked aos comandos cargo (igual ao CI).
  --skip-network-loopback   Exclui testes que abrem socket TCP em 127.0.0.1
                            (crates kit-llm, kit-web-fetch, chieko-web e o caso
                            RE-7 em parity-tests) para uso em sandboxes sem rede.
  --with-mcp-smoke          Executa também scripts/check-mcp-client-smoke.sh nos
                            6 binários MCP recém-compilados em target/debug.
  --dry-run                 Imprime os comandos que seriam executados sem rodá-los.
  -h, --help                Exibe esta ajuda e sai.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --locked)
      LOCKED=1
      shift
      ;;
    --skip-network-loopback)
      SKIP_LOOPBACK=1
      shift
      ;;
    --with-mcp-smoke)
      WITH_MCP_SMOKE=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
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

step() {
  printf '\n==> %s\n' "$1"
}

run_cmd() {
  if [[ "$DRY_RUN" -eq 1 ]]; then
    printf '[dry-run] '
    printf '%q ' "$@"
    printf '\n'
    return 0
  fi
  "$@"
}

check_fixture_secrets() {
  local dirs=()
  local candidate
  for candidate in crates/kit/llm/tests/fixtures tests/golden; do
    if [[ -d "$candidate" ]]; then
      dirs+=("$candidate")
    fi
  done

  if [[ "${#dirs[@]}" -eq 0 ]]; then
    echo "AVISO: nenhum diretório de fixtures encontrado."
    return 0
  fi

  if [[ "$DRY_RUN" -eq 1 ]]; then
    printf '[dry-run] ! grep -rnE %q ' "$SECRET_PATTERN"
    printf '%q ' "${dirs[@]}"
    printf '\n'
    return 0
  fi

  if grep -rnE "$SECRET_PATTERN" "${dirs[@]}"; then
    echo "ERRO: possível segredo detectado em fixtures de teste." >&2
    exit 1
  fi
  echo "OK: nenhum segredo detectado em fixtures (${dirs[*]})."
}

LOCKED_ARGS=()
if [[ "$LOCKED" -eq 1 ]]; then
  LOCKED_ARGS+=(--locked)
fi

step "1/6 Formatação (cargo fmt)"
run_cmd cargo fmt --all --check

step "2/6 Independência dos crates kit-*"
run_cmd scripts/check-kit-independence.sh

step "3/6 Checagem anti-segredo em fixtures"
check_fixture_secrets

step "4/6 Lint (cargo clippy)"
run_cmd cargo clippy --workspace --all-targets ${LOCKED_ARGS[@]+"${LOCKED_ARGS[@]}"} -- -D warnings

step "5/6 Compilação dos binários (cargo build --bins)"
run_cmd cargo build --bins ${LOCKED_ARGS[@]+"${LOCKED_ARGS[@]}"}

if [[ "$WITH_MCP_SMOKE" -eq 1 ]]; then
  step "5b/6 Smoke stdio dual-era nos 6 servidores MCP"
  run_cmd scripts/check-mcp-client-smoke.sh --target-dir target/debug
fi

step "6/6 Testes do workspace (CHIEKO_GOLDEN_TARGET_DIR=target)"
if [[ "$SKIP_LOOPBACK" -eq 1 ]]; then
  echo "Nota: --skip-network-loopback ativo (pulando kit-llm, kit-web-fetch, chieko-web e teste loopback RE-7 de parity-tests)."
  run_cmd env CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace \
    ${LOCKED_ARGS[@]+"${LOCKED_ARGS[@]}"} \
    --exclude kit-llm \
    --exclude kit-web-fetch \
    --exclude chieko-web \
    -- --skip mcp_web_search_refuses_private_host_by_default_like_python_re7
else
  run_cmd env CHIEKO_GOLDEN_TARGET_DIR=target cargo test --workspace \
    ${LOCKED_ARGS[@]+"${LOCKED_ARGS[@]}"}
fi

if [[ "$DRY_RUN" -eq 1 ]]; then
  printf '\n[dry-run] Verificação concluída sem executar comandos.\n'
else
  printf '\nOK: verificação do workspace concluída com sucesso.\n'
fi
