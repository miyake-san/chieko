# Referência de `settings.json` — Chieko (ADR-016)

Camada de configuração em camadas para seleção de modelos e provedores BYOK
(**bring your own key**). Espelha o modelo do VS Code: arquivo de escopo do
usuário + arquivo de escopo do workspace, mesclados com precedência explícita.

> **Nunca coloque chaves reais neste arquivo.** As chaves de API permanecem apenas
> em variáveis de ambiente do processo, referenciadas indiretamente por
> `{"env": "NOME_DA_VARIÁVEL"}` (`KeyRef`). O Chieko não carrega `.env` e nunca
> grava segredos em disco.

---

## 1. Formato e precedência

Os arquivos são JSON estrito (sem comentários) e usam chaves em `snake_case`,
reutilizando os tipos já existentes de `kit-llm` e `kit-router` — sem camada de
mapeamento.

### Arquivos e ordem de precedência (menor → maior)

| Escopo | Caminho | Precedência |
|---|---|---|
| Padrão (built-in) | fixo no código | mais baixo |
| Usuário | `$CHIEKO_SETTINGS_PATH`, senão `~/.chieko/settings.json` | |
| Workspace | `./.chieko/settings.json` (apenas o diretório atual, **não sobe diretórios**) | |
| Flags de CLI | `--model`, `--provider`, … | mais alto |

Objetos mesclam por chave. Vetores (`llm.models[]`) são **substituídos**, não
concatenados (mesmo comportamento do VS Code).

### Exemplo de `~/.chieko/settings.json` (usuário)

```json
{
  "$schema": "file:///Users/seu-usuario/.chieko/schemas/settings-v1.json",
  "llm.providers": {
    "anthropic": { "kind": "anthropic", "api_key": { "env": "ANTHROPIC_API_KEY" }, "locality": "cloud" },
    "openrouter": { "kind": "openai", "preset": "openrouter", "api_key": { "env": "OPENROUTER_API_KEY" }, "locality": "cloud" },
    "local": { "kind": "openai", "base_url": "http://127.0.0.1:1234/v1", "allow_loopback": true, "locality": "local" }
  },
  "llm.models": [
    { "id": "main", "provider": "anthropic", "model": "claude-sonnet-5-5",
      "tasks": ["deep", "judge"],
      "capabilities": { "json_schema_strict": "supported" },
      "input_cost_per_1k_micros": 3000, "output_cost_per_1k_micros": 15000 },
    { "id": "quick", "provider": "anthropic", "model": "claude-haiku-5-5",
      "tasks": ["quick"] },
    { "id": "spare", "provider": "openrouter", "model": "<id-do-catalogo>",
      "tasks": ["quick", "deep"], "context_window": 128000 }
  ],
  "llm.privacy": "any",
  "llm.budget_micros": 2000000,
  "llm.max_output_tokens": 4096,
  "llm.catalog.ttl_hours": 24
}
```

### Exemplo de `./.chieko/settings.json` (workspace)

O workspace **pode apenas escolher** entre provedores já definidos no escopo do
usuário. Ele **não pode** definir `llm.providers` (regra de segurança fail-closed:
bloqueia exfiltração de chave por repositório clonado).

```json
{
  "$schema": "file:///repositorio/chieko/.chieko/schemas/settings-v1.json",
  "llm.models": [
    { "id": "main", "provider": "anthropic", "model": "claude-sonnet-5-5", "tasks": ["deep", "judge"] }
  ],
  "llm.privacy": "local_only",
  "llm.budget_micros": 500000
}
```

### `$schema`

O carregador do Chieko ignora o valor de `$schema`. O comando
`chieko settings schema` grava o esquema JSON localmente, e o usuário aponta
`$schema` para esse caminho. A URL acima é um identificador opaco; nenhuma busca
de rede é feita para validar o esquema.

---

## 2. `KeyRef` — referência indireta de chave

Toda chave de provedor é declarada como um objeto `KeyRef` que nomeia apenas a
variável de ambiente:

```json
{ "env": "ANTHROPIC_API_KEY" }
```

Regras de segurança:

- **Zero segredos persistidos:** o valor da chave nunca entra em `settings.json`,
  em `~/.chieko/cache/models.db` nem em qualquer arquivo que o Chieko grava.
- **Zero auto-load de `.env`:** o Chieko não lê `.env` por conta própria. Exporte
  as variáveis antes de rodar (`set -a; source .env; set +a`).
- Os erros mostram o **nome** da variável, nunca o valor.
- `{"env": NOME}` pode nomear qualquer variável (ex.: `AWS_SECRET_ACCESS_KEY`);
  o risco é aceito porque provedores são escopo do usuário (ver §4).

---

## 3. Mapeamento para `kit_router::ModelCandidate`

Cada entrada de `llm.models[]` vira um `ModelCandidate`:

| Campo settings | Destino | Regra |
|---|---|---|
| `id` | identificador estável da escolha do usuário | — |
| `provider` | provedor (deve existir em `llm.providers`) | obrigatório |
| `model` | id do modelo junto ao provedor | obrigatório |
| `tasks` | `ModelCandidate.tasks` | restringe roteamento (ADR-014) |
| `capabilities` | `CapabilityTable` do provedor | apenas o que o provedor declara |
| `input_cost_per_1k_micros` | custo estimado de entrada | sugestão do catálogo, só vale se escrito aqui |
| `output_cost_per_1k_micros` | custo estimado de saída | idem |
| `context_window` | janela de contexto | entry → catálogo → erro de configuração |
| `locality` | `kit_router::Locality` | entry → provedor → **sem default** |
| índice no vetor | `priority` | ordem = prioridade (menor índice vence) |

Não há `locality` padrão, igual a `kit_router::Locality`. Se `context_window`
não estiver na entrada nem no catálogo, a configuração é rejeitada com erro
explicito (não se adivinha).

---

## 4. Regras de segurança (fail-closed)

- **R5 do ADR-016:** `llm.providers` (o objeto inteiro) é **usuário-só-escopo**.
  O workspace é rejeitado se o conter, com erro nomeando a chave ofensiva. Assim
  um repositório clonado não pode redirecionar onde a sua chave é enviada.
- Endpoints customizados (`base_url` fora de loopback) exigem opt-in explícito
  e HTTPS; loopback só com `allow_loopback: true` (guarda SSRF do `kit-llm`).
- `CHIEKO_READ_ONLY=1` recusa toda ferramenta `mutating` (ADR-013 R4).
- Não há integração com keychain do SO (decisão futura por separado).

---

## 5. Cache de catálogo de modelos

Descoberta (listagem dos modelos que cada provedor expõe) é armazenada em um
banco separado de `chieko.db` (ADR-011 intacto):

```
~/.chieko/cache/models.db   (ou $CHIEKO_CACHE_DIR/models.db)
```

Tabelas:

```sql
CREATE TABLE IF NOT EXISTS catalog_fetch (
  provider_id TEXT PRIMARY KEY,
  fetched_at  TEXT NOT NULL,
  ok          INTEGER NOT NULL,
  error       TEXT,
  model_count INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS catalog_models (
  provider_id               TEXT NOT NULL,
  model_id                  TEXT NOT NULL,
  display_name              TEXT,
  context_window            INTEGER,
  max_output_tokens         INTEGER,
  lifecycle                 TEXT NOT NULL DEFAULT 'unknown',
  declared_capabilities     TEXT NOT NULL DEFAULT '{}',  -- JSON, forma de kit_llm::Capabilities
  price_hint                TEXT,                         -- JSON como retornado, nunca usado para roteamento
  extra                     TEXT NOT NULL DEFAULT '{}', -- campos restantes, redigidos
  fetched_at                TEXT NOT NULL,
  PRIMARY KEY (provider_id, model_id)
);
-- PRAGMA user_version = 1
```

- Uma atualização substitui as linhas de **um** provedor dentro de uma única
  transação, e só em caso de sucesso.
- Em falha, `catalog_fetch` recebe `ok = 0` + `error`, e as linhas antigas
  permanecem intactas (cache nunca é apagado por uma atualização falha — ADR-016
  R6).
- Preços vêm apenas do OpenRouter e a unidade não está confirmada; portanto são
  **apenas sugestões** mostradas no seletor. Só valem quando escritos no
  `settings.json`.

---

## 6. Comandos planejados (`chieko models` / `chieko settings`)

Estes comandos estão **planejados** (ADR-016, implementação em `crates/settings`
+ `crates/cli`). A tabela descreve o contrato alvo; marque como feito apenas
após a implementação correspondente.

| Comando | Efeito | Rede |
|---|---|---|
| `chieko models refresh [--provider ID]` | Lista via API do provedor e atualiza o cache. Imprime contagem e falhas por provedor. | sim |
| `chieko models list [--provider ID] [--filter TEXTO] [--include-retired]` | Lê apenas o cache (sem rede). | não |
| `chieko models select` | Seletor interativo numerado em TTY. Não-TTY requer flags. Escreve `llm.models` no arquivo do usuário. | não |
| `chieko models add PROVIDER MODEL --id ID --tasks quick,deep [--locality …]` | Entrada manual (R2: provedores sem endpoint de listagem). Escreve o arquivo do usuário. | não |
| `chieko models remove ID` | Remove uma entrada. Escreve o arquivo do usuário. | não |
| `chieko models show` | Configuração efetiva mesclada com a origem de cada valor (como `git config --show-origin`). Referências de chave mostradas apenas pelo nome. | não |
| `chieko models check [--probe]` | Compara a seleção com o cache (ausente, depreciado, retirado — ADR-016 R10). `--probe` envia uma requisição mínima por modelo selecionado, explicitamente e a um custo. | sim (com --probe) |
| `chieko settings schema [--out PATH]` | Escreve o esquema JSON para validação de editor. | não |

---

## 7. Cache de descoberta (`~/.chieko/cache/models.db`)

A descoberta (listagem dos modelos que cada provedor expõe) é armazenada em um
SQLite separado de `chieko.db`, portanto não toca o contrato ADR-011. Mesmo
esquema e regras do §5 acima.

---

## 8. O que NÃO está neste escopo (ADR-016)

- Armazenar chaves em qualquer lugar, integração com keychain do SO, ou carregar
  `.env` automaticamente.
- Migrar a configuração existente `CHIEKO_*` (variáveis de ambiente) para
  `settings.json`.
- Interface web ou desktop para seleção (reutilizam a mesma crate API depois).
- Capacidade automática por probing, troca automática de modelo ou "escolher o
  melhor modelo para mim".
- Configuração remota ou compartilhada (equipe).
