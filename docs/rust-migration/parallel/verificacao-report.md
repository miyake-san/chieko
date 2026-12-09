# Relatório — Tarefa C (verificação de fatos externos)

> 2026-12-09 · Escopo: apenas `docs/research/verificacao-fatos-externos.md` e este arquivo. Nenhum doc existente, crate,
> `Cargo.toml` ou `MEMORY.md` foi editado. Sem git commit/push/stash/reset. Nenhuma dependência adicionada.

## O que foi feito
- Li `MEMORY.md` e `crates/README.md`; extraí as afirmações factuais dos 6 docs (versões, datas, licenças, endpoints, recursos).
- Verifiquei por busca web (≈ 30 consultas) priorizando Restate, KCL, OKF v0.3, provedores e MCP/`rmcp`.
- Escrevi `docs/research/verificacao-fatos-externos.md`: tabelas por documento (doc | afirmação | veredito | evidência | correção),
  achados que mudam decisões, lista do que não foi verificado e a seção kit-mcp (revisões MCP, negociação, `rmcp`).

## Comandos executados (resumo)
| Comando | Resultado |
|---|---|
| `cat MEMORY.md crates/README.md`; `ls crates` | OK. `docs/rust-migration/parallel/` não existia (criado pela escrita do arquivo). |
| `grep` de versões/datas/licenças nos 6 docs | OK, base da lista de afirmações. |
| `curl https://modelcontextprotocol.io/specification/versioning` | **HTTP 403** (sandbox sem rede). Não contornei. |
| `cargo info rmcp`, `cargo search <9 crates>` | **Falharam** (TLS/registry). A consulta bem-sucedida foi de uma sessão anterior (`rmcp = "3.13.0"`, 12:18). |
| `search_web` ×~30 | Fonte dos vereditos (ver limitações). |

## Resultado principal
- **❌ A revisão atual do MCP é `2026-07-28`** (sem `initialize`, `server/discover` obrigatório, erro `-32022`). `kit-mcp` só implementa o handshake legado; o doc do router cita `2025-11-25`.
- `rmcp` ≥ 3.12.1/3.13.0, MSRV 1.88 + edition 2024 → **compatível com rustc 1.100.1**; suporte a revisões antigas **não confirmado**.
- Restate (licença, memória, retenção 24 h, retry, SDK 0.13.0): **confirmados**; a recomendação de log próprio se mantém.
- OKF v0.3 (datas, duas quebras, repo novo): confirmados; achei que `type` é o único campo obrigatório (o doc não diz).
- KCL `v0.13.4`/data/`export --target=rust`: **conflito**, 🔶.
- Strands Rust 0.1 preview, MSRV 1.96: ✅ (e 1.96 ≤ 1.100.1, logo não impeditivo).

## O que NÃO foi feito / verificado
- **Não abri nenhuma página primária.** A ferramenta devolve resumos sintetizados com links em redirect e só o domínio visível; por isso a coluna
  *Evidência* tem "domínio citado + trecho do resumo + URL canônica (não aberta)". ✅ = "confirmado por busca com fonte primária citada", não "lido na fonte".
  Citações literais (aspas) dos docs **não** foram cotejadas palavra a palavra.
- Lista completa de 🔶 na §3 do doc (ex.: R2 rc.2, datas exatas de R1/K1/K6/O1, SOKF/Elastic-2.0, Cursor→Grok Build, Duroxide/DBOS/Golem/Inngest, OpenAI/Anthropic headers, licenças de voz, papers de judge).
- Não testei o `kit-mcp` contra `rmcp` nem contra clientes reais (spike 0.5). Não verifiquei qual `protocolVersion` Claude Desktop/Copilot/Cursor enviam.
- Não verifiquei preços/limites de provedores: os docs **não afirmam** valores numéricos.
- `cargo fmt/clippy/test` não se aplicam (nenhum código alterado).

## Decisões tomadas
- Critério conservador: sem fonte primária citada ⇒ 🔶, nunca ✅. Divergência entre resumos ⇒ ☑️/🔶 com ambos registrados (ex.: `rmcp` 3.12.1 vs 3.13.0).
- Não usei `BypassSandbox` para obter rede (exigiria autorização do usuário); ficou só a busca web.
- Recomendações ao `kit-mcp` (§4.2 do doc) estão marcadas 💭 (design), separadas dos fatos.

## Pendências (para quem integrar)
1. Abrir as páginas primárias (spec MCP `2026-07-28` + transports, releases KCL/Restate, `crates.io/okf`, `docs.rs/sokf`) e fechar os 🔶 prioritários: F1, F3, O6–O10, R1–R2.
2. Spike 0.5: testar `rmcp` 3.13 com `initialize` em `2024-11-05/2025-03-26/2025-06-18/2025-11-25` e anotar a política de `kit-mcp` (dual-era, `-32601` antes de `initialize`).
3. Aplicar as correções da §5 do doc nos documentos originais.
4. Atualizar `MEMORY.md` (revisão MCP vigente; `kit-mcp` não implementa `2026-07-28`).
