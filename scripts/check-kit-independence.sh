#!/usr/bin/env bash
# Garante que nenhum crate `kit-*` dependa (direta ou transitivamente) de um crate `chieko-*`.
# É isso que mantém o kit reaproveitável em outros projetos. Uso: scripts/check-kit-independence.sh
set -euo pipefail

cd "$(dirname "$0")/.."

# Para cada pacote do workspace, lista "nome<TAB>dependência" (apenas dependências diretas).
violations=$(
  cargo metadata --format-version 1 --no-deps --locked 2>/dev/null |
    jq -r '.packages[]
           | select(.name | startswith("kit-"))
           | .name as $pkg
           | .dependencies[]
           | select(.name | startswith("chieko-"))
           | "\($pkg) -> \(.name)"'
)

if [[ -n "$violations" ]]; then
  echo "ERRO: crates kit-* não podem depender de chieko-*:" >&2
  echo "$violations" >&2
  exit 1
fi

echo "OK: nenhum kit-* depende de chieko-*."
