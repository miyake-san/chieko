# Relatório — `chieko memory` no CLI (ADR-015, exportável)

> **Escopo autorizado:** apenas `crates/cli/**` e este arquivo. Nenhum `git
> commit`/`push`/`stash`/`reset`. Não editei `Cargo.toml` da raiz, `MEMORY.md`,
> `crates/research/**`, `crates/executor/**` nem `crates/parity-tests/**`.
> **Data:** 2026-12-09 · edition 2024, sem `unsafe`, sem `unwrap`/`expect`/`panic` fora de testes.
> **Build isolado:** `CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-cli-memory`,
> sempre `-p chieko-cli`, nunca `--workspace`.

## 1. Arquivos alterados/criados

| Arquivo | Mudança |
|---|---|
| `crates/cli/src/lib.rs` | **+12 testes e ~840 linhas**: `Command::Memory`, `MemoryCmd` (`Export`/`Verify`/`Brief`), enums `MemoryExporterKind` e `BriefFormat`, erros `CliError::Memory`/`EventLog`/`Data`, helpers de projeção/verificação/exportação, 12 testes novos |
| `crates/cli/Cargo.toml` | `kit-fsm`, `kit-fsm-sqlite`, `kit-memory-export` (path) e `serde` (workspace); descrição atualizada |

Nenhum outro arquivo do workspace foi tocado (`git status`: só `crates/cli/Cargo.toml` e
`crates/cli/src/lib.rs` nesta área; `git diff` do `lib.rs` tem **3 linhas removidas** — os dois
`use` antigos —, ou seja, zero reformatação do código pré-existente).

## 2. Dependências adicionadas (`crates/cli/Cargo.toml`)

```toml
kit-fsm = { path = "../kit/fsm" }
kit-fsm-sqlite = { path = "../kit/fsm-sqlite" }
kit-memory-export = { path = "../kit/memory-export" }
serde.workspace = true
```

`serde_json`, `chrono`, `uuid`, `clap`, `thiserror`, `comfy-table`, `tempfile` (dev) já existiam.
Nada declarado na raiz.

## 3. Contrato implementado

### 3.1 Origem dos dados

`SqliteEventStore::open(db_path.with_file_name("harness-runs.db"))` + `EventStore::load(run_id)`
(mesmo esquema/arquivo do `chieko-mcp-harness`), depois
`kit_memory_export::project(&events, upto_seq)` com `upto_seq = max(seq)`.
Run inexistente ⇒ `CliError::NotFound("Run <uuid> not found in <path>")` e saída ≠ 0.

### 3.2 `chieko memory export`

```
chieko memory export --run-id <uuid> --exporter <okf|skill|brief|all> --out <dir> [--json]
```

- Exportadores: `OkfExporter` (bundle OKF v0.3), `SkillExporter` (`skills/<nome>/SKILL.md`),
  `BriefExporter` (`brief.md`, 9000 chars). `all` = os três, com detecção de colisão de caminho
  (erro explícito se dois exportadores gerarem o mesmo `rel_path`).
- Escrita exclusivamente via `write_atomic_if_changed(out, files, current_hash, new_hash)`:
  `new_hash = projection_sha256(&proj)`; `current_hash` é lido de `<out>/.chieko-projection-hash`
  (escrito junto com os demais arquivos). Hash igual ⇒ **nada é escrito** (`written: false`).
- Verificações do `chieko memory verify` são mescladas na projeção antes de renderizar (o
  `project()` do kit só lê verificações embutidas em `IterationCompleted`); o hash é recalculado
  com a mesma convenção do `project()` (`snapshot_sha256 = ""` → hash → assign).
- JSON: `{"run_id","exporter":[ids],"out","projection_sha256","written","files":[paths]}`.

### 3.3 `chieko memory verify`

```
chieko memory verify --run-id <uuid> --finding <key> --by <reviewer> [--json]
```

- Valida que a chave existe em `proj.findings` (senão `NotFound`) e que `--by` não é vazio
  (senão `CliError::Data`).
- Grava em `harness-verifications.json` (ao lado de `harness-runs.db`):

```json
{"schema":"chieko-memory-verifications/1",
 "runs":{"<run-uuid>":[{"finding":"finding-1",
                        "verification":{"by":"human:ana","at":"2025-01-01T00:00:00Z"}}]}}
```

  O objeto `verification` é **exatamente** `VerificationEntry` (serde direto do kit), então é
  consumível por qualquer código que fale esse contrato. Ordenação estável por
  `(at, by, finding)`; mesma tríade repetida não duplica. O `at` vem do relógio injetado em
  `run()` (`now`), nunca de `Utc::now()` dentro da lógica.
- JSON: `{"run_id","finding","by","at","tier":"human-reviewed","verifications":N}`.
- Efeito visível no bundle: `verified:` do frontmatter OKF passa a listar o revisor (testado).

### 3.4 `chieko memory brief`

```
chieko memory brief --run-id <uuid> [--max-chars 9000] [--format markdown|claude-hook] [--json]
```

- `BriefExporter::new(max_chars)`; `--max-chars` limitado por clap a `1..=9000` (contrato < 9000
  do ADR-015). `markdown` imprime o texto; com `--json` embrulha em
  `{"run_id","max_chars","format","chars","brief"}`.
- `claude-hook` imprime o JSON de `HookOutput` (`{"decision":"continue","reason":"<brief>"}`).

## 4. Comandos executados e saída

Todos com `export CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-cli-memory`:

```
cargo build -p chieko-cli                                   → Finished (sem warnings)
cargo fmt -p chieko-cli -- --check                           → exit 0
cargo clippy -p chieko-cli --all-targets -- -D warnings       → Finished, 0 warnings/erros
cargo test -p chieko-cli
    unittests src/lib.rs   → 19 passed; 0 failed
    unittests src/main.rs  →  0
    Doc-tests              →  0
cargo run -p chieko-cli -- memory --help                     → subcomandos listados (export/verify/brief)
cargo run -p chieko-cli -- memory brief --help               → --json global + --run-id/--max-chars/--format
```

**19 testes**: 7 pré-existentes (knowledge, research, reindex, CLI-0/2/3/4/6, `FINDING-3b`
`No research sessions found.`) + 12 novos de memória:

| Teste | Cobre |
|---|---|
| `memory_export_writes_okf_bundle_and_reports_json` | arquivos reais em `<out>` (`index.md`, `iter-001.md`, hash), JSON |
| `memory_export_is_idempotent_and_skips_when_hash_is_unchanged` | 2ª execução `written:false` e bundle byte-idêntico |
| `memory_export_all_produces_okf_skill_and_brief` | `index.md` + `skills/**/SKILL.md` + `brief.md` sem colisão |
| `memory_verify_persists_entry_and_promotes_tier_in_okf` | sidecar compatível com `VerificationEntry`; `human:ana` no frontmatter OKF |
| `memory_verify_is_idempotent_for_the_same_reviewer_and_clock` | não duplica verificação |
| `memory_verify_rejects_unknown_finding_and_blank_reviewer` | `NotFound` / `Data` |
| `memory_commands_fail_clearly_for_unknown_run` | os 3 subcomandos → `NotFound` |
| `memory_brief_markdown_respects_max_chars` | `--max-chars 200` respeitado; default < 9000 |
| `memory_brief_claude_hook_emits_hook_output_json` | JSON com exatamente `decision`+`reason` |
| `memory_brief_json_wraps_the_markdown` | `--json` global no `brief` |
| `memory_brief_rejects_out_of_contract_max_chars` | clap recusa `--max-chars 9001` |
| `memory_text_output_is_stable` | textos `✓ Exported …` / `Up to date: …` / `✓ Verified …` |

## 5. O que NÃO foi feito / não verificado

- **Integração com `Effect::ExportMemory` em `chieko-research`**: **não feita** — exigiria editar
  `crates/research`/`crates/executor`, fora do escopo. O CLI lê o log diretamente; nenhum evento
  `MemoryExported`/`HookRan` é emitido pelo REDUCER.
- **Hooks externos**: `HookConfig`/`prepare_hook_env` do `kit-memory-export` **não** foram usados;
  nenhum subprocesso é executado, nenhum timeout/`envAllowlist` testado de ponta a ponta (C3 do
  ADR-015 continua sem prova).
- **`claude-hook` não é um payload `SessionStart` válido**: `HookOutput` só tem
  `decision`/`reason`, então o brief viaja em `reason` com `decision: "continue"`. Claude Code
  ignora `reason` nesse caso — **este formato não injeta contexto de sessão** e não foi testado
  com um cliente real. Registrado como pendência (§6.2).
- **Validação externa `okf validate`**: não executada (não há crate/binário `okf` no projeto).
  O bundle é validado apenas pelos testes do `kit-memory-export` e por asserts locais
  (`index.md`/`iter-*.md` + frontmatter com `verified`).
- **Paridade/golden do CLI** (`crates/parity-tests`) **não** foi rodada (proibido usar
  `--workspace`/outros crates neste build isolado). Não há golden novo para `memory`.
- **Concorrência**: dois processos rodando `memory export`/`verify` no mesmo `<out>`/sidecar não
  foram testados (escrita do sidecar é `fs::write`, não atômica; só o bundle usa
  `write_atomic_if_changed`).
- **Janela de build quebrada por outro agente**: durante a sessão `crates/graph/src` estava vazio e
  o workspace não carregava (`no targets specified in the manifest`); esperei o arquivo aparecer.
  Nada disso foi alterado por mim.
- **MSRV / `cargo test --workspace`**: não executados (fora do build isolado).

## 6. Pendências

1. **`Effect::ExportMemory`** no reducer (`chieko-research`) + `Event::MemoryExported`/
   `Event::HookRan` no log, para que o export seja disparado pelo fluxo e não só por comando manual.
2. **`claude-hook` correto**: emitir o envelope `SessionStart` esperado pelo harness externo
   (`hookSpecificOutput.additionalContext`) ou estender `kit-memory-export` com um tipo próprio;
   hoje o brief vai em `HookOutput.reason` por falta de campo.
3. **Atomicidade do sidecar de verificações**: usar `write_atomic_if_changed`/`tmp+rename` e um
   lock por arquivo se dois CLIs rodarem juntos; hoje é `fs::write` direto.
4. **`--by` sem validação de formato**: aceita qualquer string não vazia; a convenção
   `human:`/`process:`/`team:`/`<producer>/<version>` não é checada (deliberado: IDs internos
   variam), mas um `--by` inválido entra no frontmatter OKF sem aviso.
5. **Licença fixa** (`CC-BY-4.0`) nos bundles: deveria vir de configuração/recurso `MemoryExport`.
6. **`memory export --out` relativo ao cwd**: resolvido contra o diretório atual (comportamento
   padrão de `PathBuf`); não há validação de que `<out>` esteja dentro do vault.
7. **Golden parity do CLI** para os três subcomandos, quando o `parity-tests` puder ser ampliado.
