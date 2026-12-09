# Relatório de hardening (ADR-010 / ADR-013 — Grill Me)

Data: 2026-12-09 · `rustc 1.100.1`, edition 2024, sem `unsafe` · Escopo editado:
`crates/kit/web-fetch/**`, `crates/web/**`, `crates/kit/fsm-sqlite/**`, `crates/executor/**` e este arquivo.

## Estado

Os 4 pacotes compilam, estão formatados, passam em `clippy --all-targets -- -D warnings` e em todos
os testes (**107 testes, 0 falhas**). Isso foi possível depois que o workspace voltou a carregar (o
bloqueio anterior era o manifest de `crates/kit/memory-export`, de outro agente). Build isolado:
`CARGO_TARGET_DIR=/Volumes/miyake-san-data/projects/chieko/target-hardening`, sempre `-p <pacote>`.

**Nada disso está commitado** (`git status`: `M` em `executor/{Cargo.toml,src/driver.rs}`,
`web-fetch/src/{fetch,guard,lib}.rs`, `web/src/{lib,main}.rs`; `??` em `fsm-sqlite/tests/{failure_modes,multiprocess}.rs`,
`web-fetch/src/ssrf_tests.rs`, `web/tests/` e neste relatório).

## Comandos executados e saída real

| Comando | Resultado |
|---|---|
| `cargo fmt -p kit-web-fetch -p chieko-web -p kit-fsm-sqlite -p chieko-executor` | aplicado (reformatou 7 arquivos meus) |
| `cargo fmt ... -- --check` (mesmos 4) | sem saída, exit 0 |
| `cargo clippy -p kit-web-fetch --all-targets -- -D warnings` | `Finished dev profile` |
| `cargo clippy -p chieko-web --all-targets -- -D warnings` | **1 erro** na 1ª vez: `clippy::manual_contains` em `crates/web/src/lib.rs:167` (`iter().any(\|h\| *h == host)`); corrigido para `self.hosts.contains(&host)`; 2ª execução: `Finished dev profile` |
| `cargo clippy -p kit-fsm-sqlite --all-targets -- -D warnings` | `Finished dev profile` |
| `cargo clippy -p chieko-executor --all-targets -- -D warnings` | `Finished dev profile` |
| `cargo test -p kit-web-fetch -p chieko-web -p kit-fsm-sqlite -p chieko-executor` (rodada final) | tudo `ok`, tabela abaixo |
| `bash scripts/check-kit-independence.sh` | `OK: nenhum kit-* depende de chieko-*.` |

Falhas encontradas pelos testes na 1ª execução (ambas **do teste**, não do código de produção):

1. `kit-web-fetch` · `every_redirect_hop_is_revalidated`: `/to-file: esperava erro de redirect recusado,
   veio Status(302)`. O `reqwest` não segue redirect para esquema não-HTTP e devolve o próprio 302
   (também seguro). Removi `/to-file` da tabela e criei `redirect_to_a_non_http_scheme_is_never_followed`
   (espera `FetchError::Status(302)` e 1 hit no servidor).
2. `kit-fsm-sqlite` · `multiprocess` (2 testes): `filho 0 não imprimiu CHILD_SEQS:`. Os filhos tinham
   escrito certo (ex.: seqs 151..300 num deles); o libtest imprime `test child_writer ... ` antes do
   marcador na mesma linha e o pai usava `strip_prefix`. Troquei por `split_once(MARK)`.

### Contagem final (saída de `cargo test`)

| Pacote | Alvo | Passaram |
|---|---|---|
| `kit-web-fetch` | lib (guard 7, extract 4, tests 6, ssrf_tests 14) | **31** |
| `chieko-web` | lib / `tests/binary.rs` | **20** / **6** |
| `kit-fsm-sqlite` | lib / `event_store` / `failure_modes` / `fsm_run` / `multiprocess` / doc-test | **4** / **5** / **15** / **4** / **3** / **1** |
| `chieko-executor` | lib | **18** |
| **Total** | | **107**, 0 falhas, 0 ignorados |

(`failure_modes` leva ~5,2 s por causa do teste de lock que espera o `busy_timeout` de 5 s.)
Os testes de socket (`127.0.0.1` e `0.0.0.0`, porta 0) **funcionaram no sandbox**: nenhum erro de
bind/connect.

## Mudanças feitas

**`kit-web-fetch`**
- `fetch.rs`: `GuardedResolver<L>` genérico sobre um `Lookup` injetável (`SystemLookup` em
  produção, mesmo comportamento); `filter_allowed` puro; `HttpFetcher::with_resolver` (`pub(crate)`).
  Documentado por que é "pinning": o `reqwest` conecta aos endereços devolvidos pelo resolvedor, sem
  2ª resolução, e nada é cacheado.
- `guard.rs` (**mudança de comportamento**): `forbidden_v6` passa a bloquear `2001::/32` (Teredo) e
  `64:ff9b:1::/48` (NAT64 local-use, RFC 8215), que antes passavam.
- Testes: IPv6 embutido (mapped pontuado/hex, IPv4-compatível, NAT64, 6to4, equivalência v4↔encapsulado,
  hosts de URL ofuscados); `ssrf_tests.rs` com DNS roteirizado + servidor em `127.0.0.1:0`: filtro,
  resolvedor sem cache, 1 resolução por fetch, host só-interno nunca chega ao socket (0 hits),
  rebinding entre fetches e **no meio de redirects**, revalidação de 7 destinos (metadata, `localhost`,
  `[::ffff:127.0.0.1]`, NAT64, 6to4, nome → IP privado, credenciais), `file://` não seguido, e controle
  positivo (redirect permitido segue). Esses testes usam `allow_private_hosts=false` e um predicado de
  IP de teste que aceita só o loopback (para alcançar o servidor local).

**`chieko-web`**
- `validate_bind`/`BindError` (extraídos de `main.rs`); token vazio = ausente também em `AppState::new`.
- `constant_time_eq` sem saída antecipada por tamanho (`black_box`).
- **Host/Origin**: `HostGuard` + `AppState::with_host_guard`, middleware mais externo, `403 {"detail": ...}`.
  Em loopback o padrão agora é **ligado** (`localhost`, `127.0.0.1`, `::1`); `CHIEKO_WEB_ALLOWED_HOSTS=a,b`
  troca a lista, `*` desliga; fora de loopback o padrão é desligado (o token é a fronteira).
  **Muda o comportamento padrão em loopback.**
- Testes unitários + `tests/binary.rs` com o **binário real** (recusa de bind sem token em 4 hosts + token
  vazio; loopback com Host/Origin forjados → 403; `*`; lista própria; `0.0.0.0` com token → 401/200).

**`kit-fsm-sqlite`** (só testes; sem mudança em `src/`)
- `multiprocess.rs`: 3 processos do SO × 1500 appends no mesmo `run_id` (o teste re-executa o próprio
  executável filtrando `child_writer`; largada por arquivo `.go`); mais 2 runs distintas no mesmo arquivo.
- `failure_modes.rs`: arquivo não-SQLite, truncado, diretório no lugar do arquivo, pai que é arquivo, JSON
  corrompido (7 formas), BLOB não-UTF-8, `seq` negativo, `seq = i64::MAX`, tabela alheia, arquivo e diretório
  somente-leitura (Unix), lock externo além do `busy_timeout`, leitura não bloqueada por escritor (WAL).

**`chieko-executor`**
- `driver.rs`: não usa mais `kit_fsm::Run`; guarda `state`, `last_seq` e `store: Arc<Mutex<S>>`; cada
  `append` roda em `spawn_blocking` (reduz → grava → avança). Novo `open_async`. `open` síncrono mantido.
  Novos erros `ExecError::Blocking` e `ExecError::LogDiverged{expected, stored}`. Bound novo `S: Send + 'static`.
- `Cargo.toml`: `tokio = { workspace = true, features = ["rt"] }`.
- Testes: E/S do log fora da thread do runtime, `append` lento não para o runtime, erro/panic do backend,
  divergência com 2 drivers no mesmo log, `open_async` ≡ `open`. 3 linhas de testes antigos ajustadas
  (campo `run` removido).

## Resultado observado nos testes de maior interesse

- **Multiprocesso**: `4500 appends em 437ms, 2 trocas de processo no log`. As seqs saíram únicas e
  contíguas (1..=4500), na ordem de cada processo, com payload ↔ seq conferidos. **Mas houve só 2 trocas:
  na prática o lock de escrita do SQLite serializou os processos** (quem acabou de escrever reassume).
  Isso prova correção sob contenção de lock, **não** intercalação fina de appends. Subir de 150 para 1500
  appends por processo não mudou o número de trocas.
- **Lock externo**: `append` esperou o `busy_timeout` (~5 s), devolveu `Backend` "locked" e não consumiu seq.

## Não verificado / limitações

| Item | Status |
|---|---|
| DNS real | **Não verificado**: o rebinding é simulado por `Lookup` roteirizado. Também **não verifiquei** que o `reqwest` não re-resolve fora do resolvedor injetado, além do que os testes mostram (1 consulta por fetch). |
| Intercalação de appends entre processos | **Não demonstrada** (2 trocas; ver acima). |
| Disco cheio (`ENOSPC`) | **Não testado**: sem forma portátil sem `unsafe`/libc/FS de teste (`RLIMIT_FSIZE` mata com `SIGXFSZ`). |
| WAL em NFS/SMB | **Não coberto** (só filesystem local). |
| Timing do `constant_time_eq` | **Não medido**; só a semântica é testada. |
| `Persister::persist` | **Ainda síncrono** dentro do loop async. |
| Cancelamento de futuro durante `append` | **Documentado, sem teste.** |
| `chieko-mcp-harness` | **Não rodei `cargo test -p chieko-mcp-harness`** depois da mudança do driver; continua usando `HarnessDriver::open` síncrono. |
| Formas v6 | Não cobertas: SIIT `::ffff:0:a.b.c.d`, `100::/64`. Fuzz de `safe_join`/classificador de IP (ADR-013 passo 5) não feito. |
| Testes como root | Os de somente-leitura pulam com aviso se o usuário ignora permissões; aqui rodaram como não-root (não vi o aviso de "PULADO"). |

## Pendências / recomendações

1. Rodar `cargo test -p chieko-mcp-harness`, trocar `open` por `open_async` e tratar `LogDiverged` (reabrir
   a pesquisa). Correção definitiva: append condicional no `EventStore` (`kit-fsm`, fora do escopo).
2. Decidir se "Host/Origin ligado por padrão em loopback" é aceitável; documentar no README do usuário e no
   `CHANGELOG-vs-python.md` (ID novo, p.ex. WEB-5).
3. ADR-010/013: atualizar o *Skeptical Review* e só então avaliar `Accepted`. Faltam política de compactação
   (`chieko runs prune`) e `effect_id` único.
4. `MEMORY.md` §2.7–8 (limitações conhecidas) ficou desatualizado; não editei (fora do escopo).
5. Considerar mover `Persister::persist` para `spawn_blocking`.
6. Commit pendente dos arquivos listados em "Estado", sem tocar em `.legacy-python`, `crates/spikes` e
   `crates/kit/memory-export`.
