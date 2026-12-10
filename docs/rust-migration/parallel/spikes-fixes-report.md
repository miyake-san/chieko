# Relatório de Correções dos Spikes 0.5 e 0.6

> Data: 2026-12-09 · Escopo editado: `crates/kit/frontmatter/**`, `crates/kit/mcp/**` e este arquivo.

## Resumo

| Crate | Spike | Achado | Status |
|-------|-------|--------|--------|
| `kit-frontmatter` | 0.6 (YAML) | Emissor não escapava `U+2028` (LS), `U+2029` (PS), `U+007F` (DEL) e C1 (`U+0080–U+009F`) | ✅ Corrigido + testes de regressão |
| `kit-mcp` | 0.5 (MCP) | K1: `server/discover` anunciava só `["2026-07-28"]` | ✅ Corrigido → anuncia todas as 5 versões |
| `kit-mcp` | 0.5 (MCP) | K2: requisições sem `_meta` (exceto `initialize`/`server/discover`) eram aceitas | ✅ Corrigido → rejeitadas com `-32602` |

---

## 1. `kit-frontmatter` — Spike 0.6 (YAML)

### Problema
O emissor YAML (`src/emit.rs`) usava `serde_json::to_string` para escapar strings, mas isso **não escapa**:
- `U+2028` (LINE SEPARATOR)
- `U+2029` (PARAGRAPH SEPARATOR)
- `U+007F` (DELETE)
- C1 controls `U+0080–U+009F`

Esses caracteres quebram leitores YAML/JSON (PyYAML falha com `ScannerError` para LS/PS, `ReaderError` para DEL). O spike 0.6 identificou 4 casos de round-trip falhando: `key_074` (LS como chave), `value_075` (DEL em valor), `item_075` (PS em item de lista), `key_075` (DEL como chave).

### Correção
Modificada a função `quote` em `src/emit.rs` para escapar explicitamente esses caracteres usando a forma `\uXXXX`:

```rust
fn quote(s: &str) -> String {
    let json_escaped = serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "'")));
    let inner = &json_escaped[1..json_escaped.len() - 1];
    let mut out = String::with_capacity(inner.len() + 4);
    for ch in inner.chars() {
        match ch {
            '\u{007f}' => out.push_str("\\u007f"),      // DEL
            '\u{0080}'..='\u{009f}' => {                // C1 controls
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            '\u{2028}' => out.push_str("\\u2028"),     // LINE SEPARATOR
            '\u{2029}' => out.push_str("\\u2029"),     // PARAGRAPH SEPARATOR
            other => out.push(other),
        }
    }
    format!("\"{out}\"")
}
```

### Testes de Regressão Adicionados
- `quote_escapes_del_c1_ls_ps`: verifica escape de DEL, C1, LS, PS
- `roundtrip_through_serde_json_and_back`: verifica que strings escapadas fazem round-trip limpo via `serde_json`
- `key_with_ls_is_quoted`: regressão para `key_074` (LS como chave)
- `value_with_del_is_quoted`: regressão para `value_075` (DEL em valor)
- `list_item_with_ps_is_quoted`: regressão para `item_075` (PS em item de lista)

### Validação
```bash
$ cargo fmt -p kit-frontmatter --check    ✅
$ cargo clippy -p kit-frontmatter --all-targets -- -D warnings   ✅
$ cargo test -p kit-frontmatter           ✅ 19 testes
```

---

## 2. `kit-mcp` — Spike 0.5 (MCP) — K1 e K2

### K1: `supportedVersions` no `server/discover` e no erro `-32022`

**Problema**: O `server/discover` anunciava apenas `["2026-07-28"]` (versões modernas). O erro `-32022` (`UnsupportedProtocolVersionError`) também listava só versões modernas em `data.supported`. O `rmcp` 3.13 anuncia todas as 5 revisões suportadas.

**Correção**:
1. Nova constante `ALL_SUPPORTED_PROTOCOLS` com todas as 5 versões:
   ```rust
   pub const ALL_SUPPORTED_PROTOCOLS: &[&str] = &[
       "2024-11-05",
       "2025-03-26",
       "2025-06-18",
       "2025-11-25",
       "2026-07-28",
   ];
   ```
2. `discover()` agora usa `ALL_SUPPORTED_PROTOCOLS` em `supportedVersions`
3. Erro `-32022` agora usa `ALL_SUPPORTED_PROTOCOLS` em `data.supported`

### K2: Requisições sem `_meta` rejeitadas

**Problema**: Requisições para métodos modernos (`tools/list`, `tools/call`, `ping`) sem `_meta[protocolVersion]` eram tratadas como legacy e aceitas. O `rmcp` rejeita com `-32602` (invalid params). A spec moderna exige declaração de versão em cada requisição.

**Correção** na função `era_of`:
- `initialize` → Legacy (sempre)
- `server/discover` sem `_meta[protocolVersion]` → Legacy (sonda dual-era permitida)
- **Outros métodos sem `_meta[protocolVersion]` → Rejeitado com `-32602`** (K2)
- Com `_meta[protocolVersion]`: validação normal (versão string, em `MODERN_PROTOCOLS`, `clientCapabilities` presente exceto `server/discover`)

### Ajuste no `ping`
O método `ping` no `handle` não aplicava `era.stamp()`, então respostas modernas não levavam `resultType: "complete"`. Corrigido:
```rust
"ping" => rpc_result(id, era.stamp(json!({}))),
```

### Testes Adicionados/Atualizados

**K1**:
- `discover_announces_all_supported_versions_k1`
- `discover_with_unsupported_version_returns_32022_with_all_supported_k1`
- `modern_request_with_unknown_version_returns_32022_with_all_supported_k1`
- `modern_unsupported_version_error_lists_all_supported_k1`

**K2**:
- `tools_list_without_meta_is_rejected_k2`
- `tools_call_without_meta_is_rejected_k2`
- `server_discover_without_meta_is_allowed_k2` (ainda permitido)
- `initialize_without_meta_is_allowed` (ainda permitido)
- `modern_request_without_protocol_version_is_rejected_k2`
- `legacy_requests_ignore_unrelated_meta` (agora falha com -32602, comportamento correto)

**Outros**:
- `notifications_get_no_response_and_ping_works` (atualizado para esperar `resultType` em ping moderno)
- `lists_tools_with_schemas_and_hints` (usa `modern()` helper)
- `calls_tool_and_maps_errors_to_is_error` (usa `modern()` helper)
- `unknown_tool_is_plain_text_without_is_error` (usa `modern()` helper)
- `read_only_blocks_mutating_tools_only` (usa `modern()` helper)
- `protocol_errors` (atualizado: método desconhecido sem `_meta` → -32602)

### Validação
```bash
$ cargo fmt -p kit-mcp --check           ✅
$ cargo clippy -p kit-mcp --all-targets -- -D warnings   ✅
$ cargo test -p kit-mcp                  ✅ 23 testes
$ bash scripts/check-kit-independence.sh ✅
```

---

## 3. O que NÃO foi verificado

| Item | Motivo |
|------|--------|
| Spec primária do MCP (`modelcontextprotocol.io/specification/2026-07-28/server/discover` e `/basic/transports/stdio`) | Não consegui abrir a página primária; baseei-me no `rmcp` 3.13 (verificado no código-fonte) e na ADR-012 que cita a spec |
| Comportamento de clientes reais (Claude Desktop, Copilot, Cursor) | Fora do escopo; continua aberto (pergunta C2 da ADR-12) |
| Se `supportedVersions` deve incluir versões legacy em servidor dual-era | Não confirmado na spec primária; alinhei com comportamento do `rmcp` |
| Se `data.supported` no `-32022` deve incluir versões legacy | Não confirmado na spec primária; alinhei com comportamento do `rmcp` |

---

## 4. Arquivos Alterados

```
crates/kit/frontmatter/
└── src/emit.rs          # Escape de LS, PS, DEL, C1 + 5 testes de regressão

crates/kit/mcp/
└── src/lib.rs           # K1: ALL_SUPPORTED_PROTOCOLS; K2: rejeição sem _meta; ping com era.stamp + 10 testes

docs/rust-migration/parallel/
└── spikes-fixes-report.md  # Este relatório
```

---

## 5. Conformidade ADR

| ADR | Item | Status |
|-----|------|--------|
| ADR-011 | Escape de `U+2028`/`U+2029`/`U+007F` no emissor YAML | ✅ Resolvido (era condição C2) |
| ADR-012 | K1: `supportedVersions` completo em `server/discover` | ✅ Corrigido |
| ADR-012 | K2: Rejeição de requisições sem `_meta` | ✅ Corrigido |
| ADR-012 | `ping` moderno com `resultType` | ✅ Corrigido |

---

## 6. Próximos Passos Recomendados

1. **Verificar spec primária do MCP** para confirmar K1/K2 quando o acesso for possível
2. **Testar com clientes reais** (Claude Desktop, Copilot, Cursor) seguindo `passo-a-passo-verificacao-spikes.md`
3. **Atualizar ADR-012** para `Accepted` após validação com clientes reais
4. **Revisar `tests/golden`** para decidir caso `mcp/web-search` (divergência RE-7)