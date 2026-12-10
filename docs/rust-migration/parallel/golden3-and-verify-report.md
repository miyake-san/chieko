# Golden3 + verificação 0.9 — relatório

Data: 2026-12-09. Escopo editado: `tests/golden/**`, `scripts/golden/**`, `crates/parity-tests/**`,
`docs/research/verificacao-fatos-externos.md` e este arquivo. Nenhum `git commit/push/stash/reset` foi executado.

## 1. Decisão RE-7 (hotfix SSRF do Python vs. corpus `mcp/web-search`)

**Decisão:** abordagem mista, determinística e documentada.

- `mcp/web-search` (caso feliz, servidor local fake) agora é gerado com `CHIEKO_ALLOW_PRIVATE_HOSTS=1`
  (helper `call_with_env` em `scripts/golden/generate.py`, que restaura o ambiente em `finally`).
  O `expected.json` ficou **idêntico** ao já versionado (hash `18582e94…`).
- Novo caso `mcp/web-search-private-blocked` (gerado **sem** o opt-out), com `expect: "diverges:RE-7"` no MANIFEST.
  Texto Python: `{"error": "Host '127.0.0.1' resolves to the non-public address 127.0.0.1; refusing to fetch it (set CHIEKO_ALLOW_PRIVATE_HOSTS=1 for deliberate local use)."}`.
- Novo teste Rust `mcp_web_search_refuses_private_host_by_default_like_python_re7`: usa `HttpFetcher` com
  `FetchPolicy::default()` + `WebHandler`, confirma `{"error": …}` com o mesmo conjunto de chaves do Python
  e que **nenhuma conexão** chegou ao listener local (`accept()` → `WouldBlock`).
- Observação: o erro continua como texto `{"error":…}` sem `isError` (D-mcp-2), igual ao Python.
- `stdio/web-search.expected.json` mudou por causa do hotfix (`URL scheme '' is not allowed; use http or https.`);
  segue `diverges:RE-7`.

Motivo: o Rust (`kit-web-fetch`) já usa o mesmo nome de variável e o mesmo padrão (bloquear). Os dois lados
passam a ser comparados nos dois modos, sem enfraquecer o padrão seguro.

## 2. Decisão FINDING-3 (tabelas Rich vs comfy-table)

Reanálise dividiu o achado:

- **3a (glifos/centralização):** continua aceito. O teste agora compara **título e células** (helper `table_cells`,
  separa por `│ ┃ ┆`) em `knowledge list` (`[ID,Title,Updated]` / `[00000000,Nota,2025-03-09]`), não só o exit code.
- **3b (`research list` vazio):** a afirmação anterior de "conteúdo equivalente" estava **errada**. Python imprime
  `No research sessions found.`; Rust imprime tabela vazia (título "Research Sessions", cabeçalho
  `ID,Title,Status,Sources`). É divergência real de conteúdo; o teste agora **trava o comportamento atual** com
  `assert_ne!` e comentário de como trocar. A correção fica em `crates/cli` (fora do meu escopo) → pendência.
- O teste `cli_table_renderer_is_not_byte_identical_to_rich` segue `#[ignore]` (FINDING-3).

`tests/golden/FINDINGS.md` e `tests/golden/README.md` foram atualizados (seção "RE-7 e o corpus", nota sobre
`CHIEKO_GOLDEN_TARGET_DIR`).

## 3. Saídas reais

### 3.1 `scripts/golden/generate.py`
Sem saída no stdout. Executado duas vezes; o hash agregado da árvore `tests/golden` foi **idêntico**:

| Item | SHA-256 |
|---|---|
| árvore `tests/golden` (agregado, 2 execuções) | `d241224d510d5c9fdbdb55a35f6342849b4d185862996bc73aa7f6dffee8dd5e` |
| `mcp/web-search.expected.json` | `18582e94…` (inalterado) |
| `stdio/web-search.expected.json` | `76c8d9c6…` |
| `MANIFEST.json` | `5f374baa…` |

`MANIFEST.git_head` = `9ea9f2065539936780ec0ca17c443bbd9f599a53`. (Hashes truncados: os valores completos dos
três últimos não foram preservados aqui; recalcule com `shasum -a 256` se precisar.)

### 3.2 `cargo test -p parity-tests`
Comando: `CARGO_TARGET_DIR=…/target-golden3 CHIEKO_GOLDEN_TARGET_DIR=target-golden3 cargo test -p parity-tests`
(binários dos 5 servidores MCP compilados antes, com `-p` de cada crate).

```
running 23 tests
… (todos ok; 1 ignored: cli_table_renderer_is_not_byte_identical_to_rich, FINDING-3)
test result: ok. 22 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.16s
```

Sem `CHIEKO_GOLDEN_TARGET_DIR`, o teste stdio usa `target-golden2`, cujos binários estavam **antigos**; por isso
apontei para `target-golden3`.

### 3.3 fmt / clippy
- `cargo fmt -p parity-tests -- --check`: limpo (após rodar `cargo fmt -p parity-tests`; a primeira checagem acusou diferenças).
- `cargo clippy -p parity-tests --all-targets -- -D warnings`: **FALHA** por código de outro agente em
  `crates/kit/frontmatter/src/emit.rs` (`doc_lazy_continuation`). Fora do meu escopo.
- `cargo clippy -p parity-tests --all-targets --no-deps -- -D warnings`: passou para `parity-tests`.
  (Isto não equivale ao comando exigido; reporto a diferença.)

## 4. Verificação 0.9 (detalhes na §6 de `docs/research/verificacao-fatos-externos.md`)

Canal: `curl` foi **negado por permissão** (não por rede); usei WebFetch via subagentes (extração por modelo,
truncamento ~40k). Então ✅ = texto literal visível no trecho lido.

**Promovidos a ✅ (14):** licença Apache-2.0 do OKF; SPEC v0.3 (`type` único obrigatório; tiers); crate `okf` 0.3.0
(24/11/2026, Apache-2.0); `sokf` existe; KCL v0.13.4 (08/12) e `--target=rust` na v0.13.3; Restate `v1.8.2-rc.2` e
BSL 1.1 / Change Date 4 anos / Apache-2.0; Gemini `POST /v1beta/interactions`, `previous_interaction_id`,
`x-goog-api-key`; Anthropic `POST /v1/messages`, `output_config.format` json_schema; OpenAI `/responses` e `/chat/completions`.

**Mantidos 🔶:** data da `v1.8.1` e selo "Latest" (Restate); datas de lançamento OKF v0.2/v0.3 e "lançado pelo Google
Cloud"; depreciação do repo `GoogleCloudPlatform` (não encontrada); regra de quebra de `tags`; eventos SSE do Gemini
(`interaction.*`/`step.*`/`[DONE]` — ausentes na página nova); `additionalProperties:false` obrigatório (só resumo);
URL completa e Bearer da OpenAI (só resumo); existência de `okf new`/`--fix`.

**Correções aos docs:** `sokf` está em **0.11.0** (doc dizia 0.3.0); crate `okf` é de **terceiro** (W4G1/okf);
conflito do KCL resolvido a favor do doc original; hosts movidos (`ai.google.dev` → `aistudio.google.com`,
`platform.openai.com` → `developers.openai.com`, `docs.anthropic.com` → `platform.claude.com`);
`anthropic-version` aparece como opcional na referência.

## 5. Pendências

1. **3b:** decidir se `crates/cli` passa a imprimir `No research sessions found.` (e então inverter o `assert_ne!` no teste).
2. Default de `CHIEKO_GOLDEN_TARGET_DIR` (`target-golden2`) pode apontar para binários velhos; considerar compilar
   os binários no próprio teste ou falhar se forem mais antigos que o código.
3. Reverificar com bytes brutos (fora do WebFetch) os itens 🔶 acima, em especial SSE do Gemini, auth/URL da OpenAI,
   regra `additionalProperties` e a data da `v1.8.1`.
4. Donos dos docs de ADR/provedores: aplicar as correções da §6.3 (sokf 0.11.0, okf de terceiro, hosts novos).
5. `clippy -D warnings` completo só passa quando `kit-frontmatter` corrigir `doc_lazy_continuation`.
6. Commits: nenhum feito por mim. Os arquivos desta tarefa e os da tarefa anterior (hardening) seguem como
   modificações não commitadas no `git status`.
