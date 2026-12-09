"""Oráculo Python do spike YAML (ADR-011): o que o PyYAML do legado (via python-frontmatter,
SafeLoader, YAML 1.1) entende dos mesmos casos que os parsers Rust recebem.

Uso (a partir da raiz do repositório, com o ambiente legado):

    uv run --offline --frozen --directory .legacy-python python \
        ../crates/spikes/yaml_oracle.py oracle ../crates/spikes/data/yaml-cases.txt ../crates/spikes/data/yaml-oracle.json
    uv run --offline --frozen --directory .legacy-python python \
        ../crates/spikes/yaml_oracle.py emitted <emitted.json> <saida.json>

Convenções de JSON (iguais às do lado Rust): float especial -> {"$float": "inf|-inf|nan"};
data/hora (PyYAML resolve `2025-01-01` como `date`) -> {"$ts": iso}; erro -> {"$error": nome};
raiz que não é mapa -> {"$notmap": true}; inteiro fora de i64/u64 -> {"$bigint": texto}.
"""

from __future__ import annotations

import datetime as dt
import json
import math
import re
import sys

import yaml
from frontmatter.default_handlers import YAMLHandler

HANDLER = YAMLHandler()
HEADER = re.compile(r"^#### (\S+)\n", re.MULTILINE)


def split_cases(text: str) -> dict[str, str]:
    parts = HEADER.split(text)
    # parts = [prefixo, nome1, corpo1, nome2, corpo2, ...]
    return {parts[i]: parts[i + 1] for i in range(1, len(parts), 2)}


def key_text(key: object) -> str:
    if key is None:
        return "null"
    if isinstance(key, bool):
        return "true" if key else "false"
    return str(key)


def conv(value: object) -> object:
    if isinstance(value, bool) or value is None or isinstance(value, str):
        return value
    if isinstance(value, int):
        if -(2**63) <= value < 2**64:
            return value
        return {"$bigint": str(value)}
    if isinstance(value, float):
        if math.isnan(value):
            return {"$float": "nan"}
        if math.isinf(value):
            return {"$float": "inf" if value > 0 else "-inf"}
        return value
    if isinstance(value, (dt.datetime, dt.date)):
        return {"$ts": value.isoformat()}
    if isinstance(value, bytes):
        return {"$bytes": value.hex()}
    if isinstance(value, (set, frozenset)):
        return {"$set": sorted(str(v) for v in value)}
    if isinstance(value, (list, tuple)):
        return [conv(v) for v in value]
    if isinstance(value, dict):
        return {key_text(k): conv(v) for k, v in value.items()}
    return {"$unknown": type(value).__name__}


def leaves(value: object, memo: dict[int, int]) -> int:
    """Conta folhas expandidas sem materializar (PyYAML compartilha os objetos dos aliases)."""
    if isinstance(value, (list, tuple, dict)):
        ident = id(value)
        if ident not in memo:
            items = value.values() if isinstance(value, dict) else value
            memo[ident] = sum(leaves(v, memo) for v in items)
        return memo[ident]
    return 1


def load(src: str) -> object:
    try:
        raw = HANDLER.load(src)
    except Exception as exc:  # noqa: BLE001 - o spike quer o nome de qualquer falha
        return {"$error": type(exc).__name__}
    if raw is None:
        return {}
    if not isinstance(raw, dict):
        return {"$notmap": True}
    return raw


def run_oracle(cases_path: str, out_path: str) -> None:
    with open(cases_path, encoding="utf-8") as fh:
        cases = split_cases(fh.read())
    out: dict[str, object] = {}
    for name, src in cases.items():
        raw = load(src)
        if name.startswith("alias_bomb") and isinstance(raw, dict) and "$error" not in raw:
            out[name] = {"$leaves": leaves(raw, {})}
        else:
            out[name] = conv(raw)
    with open(out_path, "w", encoding="utf-8") as fh:
        json.dump(out, fh, ensure_ascii=False, indent=1, sort_keys=True)
        fh.write("\n")
    print(f"oráculo: {len(out)} casos, PyYAML {yaml.__version__}")


def run_emitted(in_path: str, out_path: str) -> None:
    """Lê o que o emissor Rust (`kit_frontmatter::render`) escreveu e vê se o Python recupera o mesmo."""
    import frontmatter

    with open(in_path, encoding="utf-8") as fh:
        docs = json.load(fh)
    out: dict[str, object] = {}
    for name, doc in docs.items():
        try:
            post = frontmatter.loads(doc["rendered"])
            got = conv(post.metadata)
        except Exception as exc:  # noqa: BLE001
            out[name] = {"ok": False, "got": {"$error": type(exc).__name__}}
            continue
        out[name] = {"ok": got == doc["original"], "got": got}
    with open(out_path, "w", encoding="utf-8") as fh:
        json.dump(out, fh, ensure_ascii=False, indent=1, sort_keys=True)
        fh.write("\n")
    bad = [k for k, v in out.items() if not v["ok"]]
    print(f"emitido: {len(out)} documentos, {len(bad)} divergem do original: {bad}")


if __name__ == "__main__":
    mode, src_path, dst_path = sys.argv[1], sys.argv[2], sys.argv[3]
    if mode == "oracle":
        run_oracle(src_path, dst_path)
    elif mode == "emitted":
        run_emitted(src_path, dst_path)
    else:
        raise SystemExit(f"modo desconhecido: {mode}")
