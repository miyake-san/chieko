# Relatório dos spikes 0.5 (`rmcp` + stdio) e 0.6 (parser YAML)

> Data: 2026-12-09 · Código: `crates/spikes/` (descartável, `publish = false`, ninguém depende dele) ·
> Bloqueiam o aceite das [ADR-011](../../adr/ADR-011-storage-data-contract-markdown-sqlite.md) e
> [ADR-012](../../adr/ADR-012-binary-topology-and-mcp-transport.md).
> Tudo abaixo foi **executado nesta máquina** salvo o que está em "Não verificado".

## 1. Recomendações (resumo)

| ADR | Recomendação | Confiança |
|---|---|---|
| **011** (YAML) | **Manter `serde_yaml_ng` 0.10** atrás de `kit-frontmatter/src/yaml.rs` e fechar o backend como definitivo (deixa de ser "provisório"). `serde_norway` não traz nada: deu resultado idêntico em todos os casos. `saphyr` fica como alternativa documentada, **não adotar agora** (aborta o processo com aninhamento em bloco profundo). Condições: (a) **corrigir o emissor** do `kit-frontmatter` (escapar `U+007F` e `U+2028`, ver §2.4); (b) limitar o tamanho do frontmatter; (c) manter o teste `yaml_depth` em CI. | Média-alta: a decisão é robusta porque os três leem igual os dados reais; o que decide é segurança contra arquivo hostil |
| **012** (MCP) | **Aceitar a Alternativa C como está (`kit-mcp` dual-era) e NÃO migrar para `rmcp` agora.** O `rmcp` 3.13 se comporta como servidor dual-era nas 5 revisões, mas custa +36 pacotes e +40% de binário e **diverge em 5 pontos** que o contrato do Chieko fixa (§3.3). Reavaliar o `rmcp` se surgir necessidade de HTTP/OAuth/resources/prompts. | Alta quanto ao servidor; **continua aberta a pergunta C2 (clientes reais)**, que este spike não fecha |

Dois itens para **revisar no `kit-mcp`** que o spike expôs (§3.3, achados K1/K2).

## 2. Spike 0.6 — parser YAML

### 2.1 Método

- **Casos**: `crates/spikes/data/yaml-cases.txt`, 47 blocos de frontmatter reais e extremos: datas sem aspas, UUID, `yes/no/on/off/y/n`,
  nulos, números 1.1 × 1.2 (`0755`, `0o755`, `0b101`, `1_000`, `1:30`, `1e3`, `.inf`), `tags` escalar × lista, Unicode, multilinha
  (`|`, `>`, `|-`, `|+`), valores vazios, chaves duplicadas e não-string, aliases (inclusive o `&id001` que o PyYAML escreve), merge `<<`,
  tags explícitas, erros de sintaxe, topo que não é mapa, bomba de aliases.
- **Três backends**, mesma normalização para `serde_json::Value` (a do `yaml.rs`): `serde_yaml_ng` 0.10.0, `serde_norway` 0.9.42, `saphyr` 0.4.1.
- **Duas referências**: (1) **oráculo PyYAML** 6.0.3 pelo `YAMLHandler` do `python-frontmatter` do legado (SafeLoader, YAML 1.1) — `crates/spikes/yaml_oracle.py`,
  resultado em `data/yaml-oracle.json`; (2) **YAML 1.2 core schema** escrito à mão em `data/yaml-expect-1.2.json` (4 casos ficam sem referência: `big_numbers`, `complex_key`, `percent_start`, `alias_bomb_6_levels`).
- **Ida e volta do emissor**: o que `kit_frontmatter::render` escreve para 265 documentos (88 strings "difíceis" × valor/item de lista/chave + 1 misto) é relido por cada parser e pelo PyYAML.
- **Robustez**: aninhamento extremo em subprocesso (estouro de pilha aborta o processo); benchmark em release.

### 2.2 Placar (47 casos)

| parser | = PyYAML (data→texto conta) | ≠ PyYAML | = YAML 1.2 (de 43 com referência) | ≠ YAML 1.2 |
|---|---|---|---|---|
| `serde_yaml_ng` | 34 | 13 | 41 | 2 |
| `serde_norway` | 34 | 13 | 41 | 2 |
| `saphyr` | 34 | 13 | 42 | 1 |

Os 13 casos "≠ PyYAML" são **os mesmos nos três** e são diferenças de YAML 1.1 × 1.2 (não de qualidade do parser). Tabela completa por caso: `target-spikes/yaml-matrix.md` (gerada por `cargo run -p chieko-spikes --example yaml_matrix`).

### 2.3 Tabela comparativa

| Dimensão | `serde_yaml_ng` 0.10.0 | `serde_norway` 0.9.42 | `saphyr` 0.4.1 |
|---|---|---|---|
| Frontmatter realista (dump do Python, tags, Unicode, multilinha, UUID, `&id001`, `sources` estendido) | **igual ao PyYAML** | igual | igual |
| Datas sem aspas (`2025-01-01`, `…T00:00:00+00:00`) | texto (PyYAML: `date`/`datetime`) → tolerância KB-4 ok | texto | texto |
| `yes/no/on/off`, `Yes`, `NO` (YAML 1.1) | **string** (PyYAML: booleano) | string | string |
| `0755`, `010` | texto `"0755"` (preserva; 1.2 manda 755; PyYAML 493 octal) | texto | **755** (segue o 1.2; perde o zero) |
| `0b101` | **5** (fora do 1.2 core) | 5 | texto (correto no 1.2) |
| `0o755`, `0x1F` | 493, 31 | 493, 31 | 493, 31 |
| `1_000`, `1:30`, `190:20:30` | texto (PyYAML: 1000, 90, 685230) | texto | texto |
| `1e3`, `1.5e3` | float (PyYAML: texto) | float | float |
| Inteiro > u64 (`18446744073709551616`) | **erro: a nota inteira não lê** | **erro** | lê como float, com perda; `u64::MAX` também vira float |
| `1e400` | — (erro por causa do caso acima) | — | `inf` |
| Chave duplicada | erro (1.2 correto; PyYAML: última vence) | erro | erro |
| Merge `<<` | não aplica (chave comum, 1.2) | idem | idem |
| Chave complexa (`? [a, b]`) | descartada pela política do `yaml.rs` | idem | idem |
| `!!int "7"` (string entre aspas sob tag) | 7 | 7 | **"7"** (desvio) |
| Bomba de aliases (6 níveis, ~598 mil folhas) | erro `repetition limit exceeded` | idem | erro `alias expansion exceeded the maximum node budget` (o PyYAML aceita) |
| **Aninhamento extremo** (flow 1k/10k/100k níveis) | erro (limite de recursão ~128) | idem | erro `recursion limit exceeded` |
| **Aninhamento extremo em bloco** | erro em 1k/3k/10k níveis | idem | **ok em 1k; `SIGABRT` (estouro de pilha) em 3k e 10k**. Limiar medido na thread principal (8 MB): entre 1,5k e 2k níveis em debug; entre 3k e 10k em release. Não medido na thread de 2 MB do tokio (tende a ser menor) |
| `unsafe` | `unsafe-libyaml` (tradução de C, ~250 pontos `unsafe`) | `unsafe-libyaml-norway` (idem) | **nenhum `unsafe`** |
| Parse, frontmatter típico (215 B) | 7 µs | 7 µs | **4 µs** |
| Parse, 2000 sources (344 KB) | 8,3 ms | 8,4 ms | **5,0 ms** |
| Metadados | MIT, MSRV 1.64 | MIT OR Apache-2.0, MSRV 1.71 | MIT OR Apache-2.0, MSRV 1.85; "fully YAML 1.2 compliant" |
| Conformidade com YAML 1.2 (necessária ao OKF v0.3) | Aproximada: strings para `yes/no`, sem sexagesimal; desvios em `0b101` e ints grandes | idem | **Core schema à risca** (com os desvios acima) |

O benchmark mede parse **mais** conversão para `serde_json::Value`, em release; todos são irrelevantes para o produto (microssegundos).

### 2.4 Achados que valem mais que a escolha do parser

1. **Defeito no emissor do `kit-frontmatter` (`emit.rs`)** — independe do parser. De 265 documentos, 4 não voltam:
   `U+007F` (DEL) dentro de string entre aspas duplas (`value_075`, `item_075`, `key_075`) e `U+2028` como **chave** (`key_074`). `serde_yaml_ng` e `serde_norway` falham
   (`control characters are not allowed`, `mapping values are not allowed`) **e o PyYAML do legado também** (`ReaderError` / `ScannerError`). Só o `saphyr` lê. Ou seja: uma nota com DEL no título,
   escrita pelo Rust, **fica ilegível para o Python e para o parser escolhido**. Correção: escapar DEL, C1 (`U+0080–U+009F`), `U+2028/2029` como `\x7f` / ` ` no emissor. **Não editei o `kit-frontmatter`** (fora do escopo desta tarefa).
2. **Segurança contra arquivo hostil.** Os dois parsers baseados em libyaml têm limite de recursão e de repetição de alias e devolvem **erro**; o `saphyr` **derruba o processo** com aninhamento em bloco. Em um servidor MCP isso é uma
   nota maliciosa no vault matando o servidor. Mitigação possível (não testada em CI): limite de tamanho do frontmatter (1 MiB permite no máximo ~1,4k níveis em bloco) ou pré-checagem de indentação.
3. **O PyYAML é mais permissivo que os três** em chaves duplicadas (última vence) e aceita bomba de aliases. Uma nota editada à mão com chave duplicada **passa a falhar no Rust** (só aquele arquivo, conforme KB-4).
4. **Inteiros acima de `u64`** derrubam a leitura da nota em `serde_yaml_ng`/`serde_norway` (PyYAML lê como inteiro grande). Raro em frontmatter, mas é um "nota ilegível" que o legado não tinha.
5. **Chaves Python quebram em 1.1**: `1:`/`true:` colidem (`True == 1` no dict do Python); sem impacto no Rust.

### 2.5 Justificativa da recomendação (ADR-011)

Para os dados que o Chieko realmente tem (frontmatter escrito pelo PyYAML e notas do Obsidian), **os três parsers são equivalentes entre si e ao PyYAML**. As diferenças restantes são casos exóticos. Logo o critério de decisão passa a ser **segurança e manutenção**, não correção:

- `saphyr` ganha em `unsafe` (zero), YAML 1.2 exato e velocidade, mas **aborta o processo** com aninhamento em bloco, perde precisão acima de `i64` e está em 0.4.
- `serde_yaml_ng` e `serde_norway` são indistinguíveis; o primeiro já está integrado, e a diferença de manutenção (fork de `dtolnay/serde-yaml`, arquivado) é a mesma para os dois.
- A exigência de YAML 1.2 do OKF é atendida pelo `serde_yaml_ng` nos pontos que importam (`yes/no` string, sem sexagesimal, `0o755`). Os desvios (`0b101`, ints grandes) só importam se o OKF os usar; **o OKF v0.3 não foi lido na fonte primária** (ver "Não verificado").

Reabrir a escolha se: o `saphyr` ganhar limite de profundidade em bloco; ou se a política passar a proibir dependências com `unsafe`.

## 3. Spike 0.5 — `rmcp` 3.13 × `kit-mcp` por stdio

### 3.1 Método

Dois binários com o mesmo contrato (2 tools: `echo` somente-leitura, `wipe` mutante): `src/bin/kit_server.rs` (sobre `kit-mcp`) e `src/bin/rmcp_server.rs` (`rmcp` 3.13 com `#[tool]`, `#[tool_router]`, `#[tool_handler]`, transporte `stdio()`;
features `base64`, `macros`, `server`, `transport-io`, sem `chrono`). Um harness (`src/mcp.rs`) sobe cada binário como processo filho, escreve uma linha JSON por requisição e lê a resposta com prazo; cada cenário usa um processo novo.

### 3.2 Matriz (resultado medido)

`kit` = `kit-mcp` · `rmcp` = `rmcp` 3.13.0. Tabela completa e crua: `target-spikes/mcp-matrix.md` (`cargo run -p chieko-spikes --example mcp_matrix`).

| Cenário | `kit-mcp` | `rmcp` |
|---|---|---|
| L1–L4 `initialize` com `2024-11-05` / `2025-03-26` / `2025-06-18` / `2025-11-25` → `tools/list` → `tools/call` | eco da versão pedida; 2 tools; `echo` ok | **idêntico** |
| L5 `initialize` com versão futura `2099-01-01` | devolve `2025-11-25` | **idêntico** |
| M1 `server/discover` moderno, sem handshake | `supportedVersions: ["2026-07-28"]`, `resultType: complete` | `supportedVersions`: **as 5 revisões**, `resultType: complete` |
| M2 `discover` → `tools/list` → `tools/call` modernos, sem `initialize` | funciona; `resultType: complete` em todos | **idêntico** |
| M3 `tools/list` moderno com versão `2027-01-01` | `-32022`, `data.supported: ["2026-07-28"]` | `-32022`, `data.supported`: as 5 |
| M4 moderno **sem** `clientCapabilities` | `-32602` | `-32602` |
| M5 `server/discover` **sem `_meta`** | **responde** (tolerante) | `-32602` (exige `protocolVersion` e `clientCapabilities`) |
| M6 `server/discover` com versão desconhecida (sonda) | `-32022` | `-32022` |
| M7 `ping` com `_meta` moderno (a spec 2026-07-28 removeu `ping`) | responde `{}` | responde `{}` |
| U1 método desconhecido **antes** do `initialize` | **`-32601`** | **`-32602`** (trata como requisição moderna sem `_meta`) |
| U2 `tools/list` antes do `initialize`, sem `_meta` | **serve** | `-32602` |
| U3 `ping` antes do `initialize` | `{}` | `{}` |
| U4 JSON malformado, depois `initialize` válido | **`-32700 Parse error`**; sobrevive | **silêncio**; sobrevive |
| U5 sonda: `discover` moderno → `initialize` legacy → `tools/list` | funciona | funciona |
| T1 tool inexistente | texto `Unknown tool: …`, `isError: false` (paridade com o Python) | erro `-32602 tool not found` |
| T2 argumento inválido | texto, `isError: true` | texto (`failed to deserialize parameters…`), `isError: true` |
| stdout só com JSON; saída no EOF do stdin | sim, em todos os cenários | sim, em todos |

Os fatos acima estão fixados em `tests/mcp_matrix_facts.rs` e `tests/mcp_spike.rs`.

`tools/list` quase idêntico campo a campo; o `rmcp` acrescenta `"$schema": "https://json-schema.org/draft/2020-12/schema"` ao `inputSchema` e puxa `description` dos comentários de doc do campo; o nome do servidor (`serverInfo`) só sai correto porque o configurei (o padrão é o do build do `rmcp`).

### 3.3 Comparação

| Dimensão | `kit-mcp` | `rmcp` 3.13 |
|---|---|---|
| 5 revisões, `initialize` e `server/discover` | sim | **sim** (confirma C3 na prática, não só no código) |
| Pacotes únicos na árvore (`cargo tree -e normal`) | 40 | 76 (`rmcp` sozinho; vem `schemars`, `futures`, `jiff`, `uuid`, `sha2`, `darling`, `tokio-util`…) |
| Binário release do servidor mínimo (perfil do workspace: `lto=thin`, `strip`) | 1,73 MB | 2,42 MB (+40%) |
| MSRV | — (usa o do workspace) | 1.88 (toolchain local 1.100.1) |
| Ergonomia | tabela estática `ToolSpec` + `match` no handler; schema JSON escrito à mão | macros derivam o schema dos tipos e o `readOnlyHint` de `annotations(...)`; menos código por tool, mas o schema deixa de ser uma constante inspecionável sem rodar |
| Compatibilidade com o contrato do Chieko (golden, Python) | **atual** | exigiria sobrescrever `call_tool` (T1), o tratamento de método desconhecido (U1), o parse error (U4), normalizar `$schema` e fixar `serverInfo` |
| Superfície futura (HTTP streamable, OAuth, resources, prompts, sampling) | não tem | tem (features) |

Achados no **`kit-mcp`** que o spike expôs (não editei o crate):

- **K1 — `supportedVersions` do `server/discover`.** O `kit-mcp` anuncia só `["2026-07-28"]`; o `rmcp` anuncia as 5 revisões porque o mesmo servidor atende todas. Para um servidor *dual-era* a lista do `rmcp` parece mais coerente, mas
  **não confirmei na spec primária** o que um servidor dual-era deve listar. Verificar antes de mudar (e o mesmo vale para `data.supported` do `-32022`).
- **K2 — `ping`.** A spec `2026-07-28` removeu o `ping`; os dois servidores respondem `{}` mesmo com `_meta` moderno. É tolerância inofensiva; `-32601` seria o comportamento estrito.

### 3.4 Justificativa da recomendação (ADR-012)

- O desconhecido que restava na ADR (C3: "o `rmcp` serve as revisões antigas?") está **fechado na prática**: sim, e como dual-era. Mas o `kit-mcp` **também** faz tudo isso e já está integrado aos 6 servidores e aos testes de paridade.
- Trocar agora exigiria reimplementar por cima do `rmcp` justamente as divergências T1/U1/U4 que o contrato do Chieko (e o golden do Python) fixa, em troca de recursos que o Chieko não usa (HTTP, OAuth, resources, prompts).
- A troca continua **reversível**: o `ToolHandler` é a costura. Critérios para reabrir: precisar de transporte HTTP/OAuth/resources/prompts, ou o custo de acompanhar novas revisões no `kit-mcp` passar a doer.
- **Atualização posterior (2026-12-10 — teste real com `echo`):** Ambos os servidores spike (`spike-kit` e `spike-rmcp`) foram conectados em cliente MCP real e responderam corretamente à ferramenta `echo` (`ping spike-kit` e `ping spike-rmcp`); a ferramenta destrutiva `wipe` não foi acionada por segurança. A escolha pelo `rmcp` foi consolidada na `ADR-012` (status `Accepted`).
- **Limite original da recomendação:** na data inicial do spike, nenhum dos dois havia sido testado contra cliente real, mantendo o ponto C2 aberto naquele momento.

## 4. Comandos executados (todos com `CARGO_TARGET_DIR=target-spikes`, um por vez)

```
cargo build -p chieko-spikes [--all-targets | --bins]
cargo test  -p chieko-spikes                          # 16 testes, 0 falhas (yaml_spike 11, mcp_matrix_facts 4, mcp_spike 1)
cargo fmt   -p chieko-spikes [--check]
cargo clippy -p chieko-spikes --all-targets -- -D warnings   # limpo
cargo run -q -p chieko-spikes --example yaml_matrix        > target-spikes/yaml-matrix.md
cargo run -q -p chieko-spikes --example yaml_emit_dump -- target-spikes/emitted.json
cargo run -q -p chieko-spikes --example mcp_matrix         > target-spikes/mcp-matrix.md
cargo run -q -p chieko-spikes --example mcp_raw            # tools/list e tools/call crus (L4)
cargo run -q --release -p chieko-spikes --example yaml_bench
cargo build -q --release -p chieko-spikes --bin kit_server --bin rmcp_server --bin yaml_depth
target-spikes/{debug,release}/yaml_depth saphyr block {1500,2000,2500,3000,10000}
cargo tree -p kit-mcp -e normal --prefix none | awk '{print $1" "$2}' | sort -u | wc -l     # 40
cargo tree -p rmcp    -e normal --prefix none | awk '{print $1" "$2}' | sort -u | wc -l     # 76
cargo info serde_yaml_ng@0.10.0 | serde_norway@0.9.42 | saphyr@0.4.1 | rmcp@3.13.0
uv run --offline --frozen --directory .legacy-python python ../crates/spikes/yaml_oracle.py oracle  ../crates/spikes/data/yaml-cases.txt ../crates/spikes/data/yaml-oracle.json
uv run --offline --frozen --directory .legacy-python python ../crates/spikes/yaml_oracle.py emitted ../target-spikes/emitted.json ../target-spikes/emitted-py.json
```

Observações do ambiente:

- Os avisos `xcrun … couldn't create cache file … Operation not permitted` na compilação são do sandbox (cache sem permissão em `/var/folders`); não afetam o resultado.
- Resolver as dependências do spike acrescentou ~30 pacotes ao `Cargo.lock` da raiz (arquivo compartilhado). Nada foi declarado no `Cargo.toml` da raiz.
- Durante o trabalho o workspace ficou **quebrado por outro agente** (`crates/kit/memory-export` usava `btreemap.workspace = true` sem declarar na raiz) e nenhum `cargo` rodava; voltou sozinho. Não editei esse crate nem a raiz.
- O teste `record_extreme_nesting_outcomes` leva ~70 s (gera até 50 MB de entrada por caso em bloco) e `yaml-depth.md` é regravado a cada execução.
- Arquivos do `crates/spikes` foram reformatados por `cargo fmt` fora desta sessão; e `tests/mcp_spike.rs` não foi escrito por mim (só afirma stdout limpo e saída no EOF).

## 5. NÃO verificado

- **Clientes reais (Claude Desktop/Code, Copilot, Cursor).** Na rodada inicial do spike nenhum cliente real foi executado (`~/Library/Logs/Claude/mcp.log` não registrava `protocolVersion` nem `server/discover`). Em 2026-12-10, `spike-kit` e `spike-rmcp` foram conectados em cliente real e responderam à tool `echo` (`ping spike-kit`, `ping spike-rmcp`; `wipe` intencionalmente não executada). A captura detalhada de cabeçalhos/negociação de cada cliente específico (Copilot/Cursor) permanece como verificação complementar opcional na transição.
- **Qual lista de versões um servidor dual-era deve anunciar em `supportedVersions`/`data.supported`** (achado K1): comparei os dois servidores, não reli a spec primária neste spike.
- **Spec `2026-07-28` e `ping`** (K2): afirmo a remoção com base na ADR-012 / revisão anterior, não reli a spec aqui.
- **OKF v0.3 e YAML 1.2**: não li a especificação do OKF; a conformidade com 1.2 foi medida contra o core schema (YAML 1.2.2) escrito por mim em `yaml-expect-1.2.json`. Erros nessa expectativa afetam a coluna "= YAML 1.2".
- **Limiar do aborto do `saphyr` em thread do tokio (pilha de 2 MB / `spawn_blocking`)** e o efeito do limite de tamanho do frontmatter como mitigação: só medi a thread principal (8 MB).
- **Outras versões** dos parsers/`rmcp` (medi 0.10.0 / 0.9.42 / 0.4.1 / 3.13.0) e **outros SOs** (só macOS).
- **Carga e concorrência** do `rmcp` (várias requisições simultâneas, cancelamento, progresso) e **modo HTTP** — só stdio, uma requisição por vez.
- Tempo de compilação limpa de cada alternativa (não medido); tamanho do binário só do servidor mínimo, não dos 6 servidores reais.
- Nada do `kit-frontmatter`/`kit-mcp` foi alterado; o defeito do emissor (§2.4) e os itens K1/K2 estão **apenas registrados**.
