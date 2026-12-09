# Revisão das ADRs 007/011/012/013 (escritas pelo agente Gemini) — 2026-12-09

Revisão de consistência + verificação em fontes primárias dos fatos externos. **Nenhum código foi
alterado nesta tarefa**; as mudanças são de documentação (`docs/adr/`).

## 1. O que foi verificado em fonte primária (✅)

Todas as consultas feitas em 2026-12-09, com `curl` a partir desta máquina.

### Especificação MCP — `modelcontextprotocol.io`

Páginas lidas (versão markdown): `/specification/versioning`, `/specification/2026-07-28/basic/versioning`,
`/specification/2026-07-28/server/discover`, `/specification/2026-07-28/basic/transports/stdio`,
`/specification/2026-07-28/changelog`.

| Fato | Resultado |
|---|---|
| Revisão vigente | **`2026-07-28`** ("The current protocol version is 2026-07-28") |
| Revisões existentes | `2026-07-28` (latest), `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`, `Draft` |
| Handshake | **removido** na revisão vigente: sem `initialize`/`notifications/initialized` |
| Versão por requisição | `_meta['io.modelcontextprotocol/protocolVersion']` (HTTP: header `MCP-Protocol-Version`) |
| Versão não suportada | `UnsupportedProtocolVersionError`, código **`-32022`**, `data.supported` + `data.requested` |
| `server/discover` | servidores **MUST** implementar; clientes **MAY** chamar. `DiscoverResult` = `supportedVersions`, `capabilities`, `_meta['io.modelcontextprotocol/serverInfo']`, `instructions`, cache (`ttlMs`/`cacheScope`) |
| Dual-era | `initialize` seleciona semântica *legacy*; `_meta` por requisição seleciona *modern* |
| Sonda stdio | cliente dual-era SHOULD sondar com `server/discover` e recuar para `initialize` em **qualquer** erro que não seja um erro moderno reconhecido; a spec **proíbe** amarrar o fallback a um código (legacy costuma devolver `-32601`/`-32602` ou nada) |
| Remoções em `2026-07-28` | `ping`, `logging/setLevel`, `notifications/roots/list_changed`; nível de log vai por `_meta` |

### `rmcp` (crates.io + código-fonte publicado)

| Fato | Resultado |
|---|---|
| Versão | **3.13.0**, publicada em 2026-12-09 (`cargo search` + API do crates.io) |
| MSRV / edição | `rust-version = 1.88`, `edition = 2024` (metadata do crates.io) |
| Revisões suportadas | `ProtocolVersion::KNOWN_VERSIONS` = `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`, `2026-07-28` |
| Constantes relevantes | `LATEST = 2026-07-28`, `LATEST_WITH_INITIALIZE = 2025-11-25`, `NO_INITIALIZE = 2026-07-28`, `has_initialize()` |
| Dual-era | há testes com `server/discover` ↔ `initialize` (`tests/test_sep_2260_request_association.rs`) |

### Outros crates

`cargo search`: `serde_yaml_ng` 0.10.0, `serde_norway` 0.9.42, `saphyr` 0.4.1 ("fully YAML 1.2
compliant"), `rusqlite` 0.43.0. API do GitHub: `dtolnay/serde-yaml` está **archived** (`archived: true`).

### Fatos do próprio repositório

19 crates no workspace; 8 binários (`cargo metadata`); `tests/golden/` com 17 casos / 37 arquivos
(`MANIFEST.json`), `mcp==2.0.0` (`uv.lock`), Python 3.13.15 (`parallel/golden-report.md`);
`tests/golden/FINDINGS.md` diz "nenhuma está aberta" (FMT-1/FMT-2 aceitos); `kit-mcp::SUPPORTED_PROTOCOLS`
= 3 revisões **sem** `2025-11-25` e sem `server/discover`; `-32601` para método desconhecido
(`crates/kit/mcp/src/lib.rs`); `constant_time_eq` + `MAX_BODY_BYTES` 1 MiB (`crates/web`);
`no_proxy()` + `GuardedResolver` + IPv4 embutido em IPv6 (`crates/kit/web-fetch`);
`MAX_READ_BYTES` 1 MB (`crates/mcp-filesystem`); `CHIEKO_READ_ONLY` (`crates/core/src/config.rs`);
Python web em `0.0.0.0` (`.legacy-python/apps/web/chieko_web/main.py:13`); Python sem WAL;
`Vault::reindex` existe; escrita Markdown atômica (`tmp` + `sync_all` + `rename`).

## 2. Inconsistências encontradas e corrigidas

| # | Onde | Problema | Correção |
|---|---|---|---|
| 1 | ADR-012, Problem Statement | dizia que `2026-07-28` vinha de "resumos de busca — páginas primárias **não abertas**" | reescrito com os fatos primários e a ressalva de que só o **comportamento dos clientes** segue não verificado |
| 2 | ADR-012, C3 | "se o `rmcp` 3.x atende as revisões antigas não está verificado" | **resolvido**: `KNOWN_VERSIONS` cobre as cinco; risco restante é churn, não cobertura |
| 3 | ADR-012, C1 | MSRV/edição do `rmcp` vinha de resumo (🔶) | ✅ metadata do crates.io (1.88 / edition 2024) |
| 4 | ADR-012, Grill | "o fato central é de segunda mão" | substituído: fato primário verificado; o desconhecido real é o cliente |
| 5 | ADR-012, Grill/Future | "seven binaries" | são **8** artefatos (6 servidores + CLI + web) |
| 6 | ADR-012, R3 vs código | R3 exige `2025-11-25`, mas `SUPPORTED_PROTOCOLS` tem só 3 revisões | marcado como *parcialmente implementado* e incluído no Migration Path |
| 7 | ADR-012, R5 | `-32601` parecia contrato com o cliente | a spec só garante "erro não-moderno"; texto ajustado e virou item de teste |
| 8 | ADR-007, Fase 7 | "the two open golden findings resolved" | não há findings abertos: viraram **FMT-1/FMT-2** (aceitos 2026-12-09) e são cobrados por equivalência semântica |
| 9 | ADR-007, Contexto | "15+ crate workspace" | 19 crates, 6 `kit-*` + 13 de domínio/teste, 8 binários |
| 10 | ADR-007, Grill | "(R6 in handoff-10)" colidia com o R6 da própria ADR (segurança) | passou a "risk R6 in `handoff-10`, recorded as C3 here" |
| 11 | ADR-007 vs ADR-013 | Fase 0 deixava "decidir se o hotfix Python ainda vale" enquanto a ADR-013 **decide** corrigir agora | alinhado: a Fase 0 remete à ADR-013 |
| 12 | ADR-007, Status | "depois que o dono responder D1, D2, D6 **abaixo**" — não há itens D no arquivo | aponta para a tabela de decisões do doc 00 §5 |
| 13 | ADR-007, Problem Statement | motivos listados "in R5/Grill Me", mas R5 é "zero infra paga" | agora "Grill Me + Justification" |
| 14 | ADR-011, Grill | "two open findings" + "was reasoned" | findings resolvidos (FMT-1/FMT-2) e a verificação real nos **dois sentidos** registrada |
| 15 | ADR-011, C3 | "nenhum comportamento Python pode ser afirmado sem um caso golden" | aceita também execução bidirecional registrada (foi o que validou FMT-1/2) |
| 16 | ADR-011, YAML | "🔶 de resumo de busca" | candidatos e arquivamento do `serde_yaml` verificados; alvo YAML 1.2 citado do doc de pesquisa OKF |
| 17 | ADR-001, C4 | emenda escrita como se já valesse, enquanto R4 diz "vale quando ADR-007 for Accepted" | C4 agora condicional, igual à R4 |
| 18 | `docs/adr/README.md` | diagrama de relações e ciclo de status ignoravam 007–013 | diagrama + texto atualizados, com "review log" |
| 19 | `docs/rust-migration/00-iniciar-migracao-rust.md` §3 | "o texto completo é escrito na Fase 0" (já foram escritos) | uma linha corrigida — **não commitada** (ver §4) |

## 3. Decisões desta revisão

1. **Não mudei a recomendação da ADR-012.** Ela continua "C agora (dual-era), B decidido por spike",
   mas o texto agora deixa explícito que C é uma escolha de **comportamento**, não de código próprio:
   o `rmcp` 3.13 já é dual-era, então a decisão pendente é sobre dependência + comportamento com
   clientes reais, não sobre cobertura de revisões.
2. **Nenhuma ADR foi marcada `Accepted`.** Depende do dono (D1/D2/D6); a emenda à ADR-001 continua
   valendo só a partir do aceite da 007.
3. **Não toquei em `MEMORY.md`** para não colidir com o outro agente que está editando o arquivo
   (ele está `M` na árvore de trabalho). O "review log" ficou em `docs/adr/README.md`.
4. **Mantive os 🔶 que ainda são honestos** (comportamento de clientes; parser YAML; OKF pré-1.0) em
   vez de "promover" o documento.

## 4. O que NÃO foi feito / não verificado

- **Comportamento de clientes reais** (Claude Desktop/Code, Copilot, Cursor): nenhum spike; o que eles
  enviam em `protocolVersion` e se sondam com `server/discover` continua desconhecido. Por isso a
  ADR-012 segue `Proposed` e o Migration Path pede o spike.
- **`rmcp` não foi executado**: as afirmações sobre ele vêm do código-fonte publicado (3.13.0), não de
  rodar servidores contra clientes.
- **Nada de código foi compilado/testado nesta tarefa** (mudança só de Markdown). O `cargo test`
  do workspace não foi rodado porque há outros agentes com trabalho em andamento na mesma árvore.
- **Não re-verifiquei** os fatos externos dos outros docs de pesquisa (Restate, KCL/Dapr, OKF v0.3,
  versões de provedores LLM) — fora do escopo desta revisão.
- **ADRs 008–010/014/015** continuam só como resumo; não foram escritas.
- A correção de uma linha no doc 00 §3 está **na árvore mas fora do commit**: o arquivo foi reescrito
  por outro agente durante esta revisão (reflow de tabelas, ~90 linhas), e commitar junto misturaria
  trabalho alheio no mesmo commit.

## 5. Pendências (para o dono)

1. Aceitar (ou rejeitar) a ADR-007: registrar a motivação real (D6) e confirmar D1/D2.
2. Rodar o spike 0.5 (matriz de clientes + `rmcp` 3.13) — é o único dado que falta para fechar 012.
3. Implementar o que a 012 já exige: `2025-11-25` em `SUPPORTED_PROTOCOLS`, `server/discover`
   (`DiscoverResult`), versão por `_meta`, `-32022` com `data.supported`.
4. Hotfix 🔴 do Python (tarefa 0.8), conforme ADR-013 Alternativa C.
5. Spike do parser YAML (ADR-011 C2) com a suíte real de frontmatter.
