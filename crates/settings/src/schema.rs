//! Tipos das configurações (ADR-016), erros e JSON Schema escrito à mão.
//!
//! O arquivo de configurações usa **chaves pontuadas no topo** (estilo VS Code):
//! `llm.providers`, `llm.models`, `llm.privacy`, `llm.budget_micros`, `llm.max_output_tokens`,
//! `llm.catalog.ttl_hours` (mais `$schema`, ignorado pelo carregador). Os campos internos são
//! `snake_case` e reutilizam os tipos `serde` de `kit-llm`/`kit-router`.
//!
//! **Nenhum segredo vive aqui**: uma chave é sempre uma referência indireta [`KeyRef`]
//! (`{"env": "NOME"}`). Mensagens de erro de desserialização passam por [`scrub_serde_message`],
//! que remove strings citadas (um segredo colado no campo errado não pode voltar num erro).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use kit_llm::{Capabilities, ProviderError, redact_text};
use kit_router::{Locality, PrivacyClass, TaskKind};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

/// Chave `$schema` (ignorada pelo carregador; serve ao editor).
pub const KEY_SCHEMA: &str = "$schema";
/// Definições de provider (somente escopo de usuário).
pub const KEY_PROVIDERS: &str = "llm.providers";
/// Modelos escolhidos (a ordem é a prioridade).
pub const KEY_MODELS: &str = "llm.models";
/// Restrição de privacidade.
pub const KEY_PRIVACY: &str = "llm.privacy";
/// Orçamento em micro-unidades.
pub const KEY_BUDGET_MICROS: &str = "llm.budget_micros";
/// Teto de tokens de saída.
pub const KEY_MAX_OUTPUT_TOKENS: &str = "llm.max_output_tokens";
/// TTL do catálogo em horas.
pub const KEY_CATALOG_TTL_HOURS: &str = "llm.catalog.ttl_hours";

/// TTL padrão do catálogo quando `llm.catalog.ttl_hours` não é definido.
pub const DEFAULT_CATALOG_TTL_HOURS: u32 = 24;

/// Identificador do JSON Schema publicado (placeholder: nenhuma busca de rede é feita).
pub const SCHEMA_ID: &str = "https://chieko.local/schemas/settings-v1.json";

const MAX_LABEL_LEN: usize = 128;
const MAX_MODEL_NAME_LEN: usize = 256;
const MAX_ENV_NAME_LEN: usize = 128;
const MAX_HOST_LEN: usize = 253;
const MAX_MESSAGE_CHARS: usize = 300;

// ───────────────────────── erros ─────────────────────────

/// Erro do crate. Nenhuma variante carrega segredo: variáveis de ambiente aparecem só pelo
/// **nome** e as mensagens vindas de `serde`/providers são redigidas.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// O arquivo de workspace tentou definir provider/endpoint (ADR-016 R5, fail-closed).
    #[error(
        "`{key}` não é permitido no arquivo de workspace: providers e endpoints só podem ser \
         definidos no arquivo de usuário (ADR-016 R5)"
    )]
    WorkspaceForbidden {
        /// Caminho pontuado da chave recusada.
        key: String,
    },
    /// A variável de ambiente referenciada por um [`KeyRef`] não existe (ou está vazia).
    #[error("variável de ambiente `{var}` ausente ou vazia")]
    MissingEnvVar {
        /// Nome da variável (nunca o valor).
        var: String,
    },
    /// O arquivo de usuário mudou desde a leitura; nada foi escrito.
    #[error("o arquivo de configurações do usuário mudou desde a leitura; releia e tente de novo")]
    ConcurrentModification,
    /// Entrada de `llm.models` inválida.
    #[error("modelo `{id}` inválido: {reason}")]
    InvalidModel {
        /// Id da entrada.
        id: String,
        /// Motivo.
        reason: String,
    },
    /// Campo obrigatório ausente numa entrada de modelo (sem valor padrão por design).
    #[error("modelo `{id}`: campo `{field}` ausente ({hint})")]
    MissingModelField {
        /// Id da entrada.
        id: String,
        /// Campo ausente.
        field: &'static str,
        /// Como corrigir.
        hint: &'static str,
    },
    /// Definição de provider inválida.
    #[error("provider `{id}` inválido: {reason}")]
    InvalidProvider {
        /// Id do provider (chave em `llm.providers`).
        id: String,
        /// Motivo.
        reason: String,
    },
    /// Configurações estruturalmente inválidas.
    #[error("configurações inválidas: {reason}")]
    InvalidSettings {
        /// Motivo (já sem strings citadas).
        reason: String,
    },
    /// Arquivo grande demais.
    #[error("{path}: arquivo maior que o limite de {limit} bytes")]
    TooLarge {
        /// Arquivo.
        path: PathBuf,
        /// Limite em bytes.
        limit: u64,
    },
    /// Nenhum diretório pessoal (`HOME`/`USERPROFILE`) nem override por variável.
    #[error("não foi possível determinar o diretório pessoal: defina HOME ou {var}")]
    NoHomeDir {
        /// Variável de override que resolveria o caminho.
        var: &'static str,
    },
    /// Falha de I/O.
    #[error("{path}: {source}")]
    Io {
        /// Arquivo ou diretório.
        path: PathBuf,
        /// Causa.
        #[source]
        source: std::io::Error,
    },
    /// JSON inválido.
    #[error("{path}: JSON inválido: {message}")]
    Json {
        /// Arquivo.
        path: PathBuf,
        /// Mensagem sem strings citadas.
        message: String,
    },
    /// Falha do SQLite do catálogo.
    #[error("cache de modelos (SQLite): {0}")]
    Db(#[from] rusqlite::Error),
    /// O banco do catálogo foi criado por uma versão futura (fail-closed).
    #[error(
        "catálogo de modelos tem user_version {found} > {supported}: recusa abrir (fail-closed)"
    )]
    CatalogVersion {
        /// Versão encontrada.
        found: i64,
        /// Versão suportada.
        supported: i64,
    },
    /// Valor inválido passado a uma função do catálogo.
    #[error("catálogo de modelos: {0}")]
    InvalidCatalogInput(String),
    /// Falha do provider ao construir o adapter ou listar modelos (mensagem já redigida).
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

// ───────────────────────── origem ─────────────────────────

/// De onde veio um valor efetivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingOrigin {
    /// Padrão embutido (nenhum arquivo definiu o valor).
    Default,
    /// Arquivo de usuário.
    User,
    /// Arquivo de workspace.
    Workspace,
}

impl fmt::Display for SettingOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Default => "default",
            Self::User => "user",
            Self::Workspace => "workspace",
        })
    }
}

// ───────────────────────── tipos ─────────────────────────

/// Tipo de provider (qual adapter do `kit-llm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderKind {
    /// Wire OpenAI (OpenAI, OpenRouter, NIM, xAI, compatíveis).
    #[serde(rename = "openai")]
    OpenAi,
    /// Anthropic Messages.
    #[serde(rename = "anthropic")]
    Anthropic,
    /// Gemini.
    #[serde(rename = "gemini")]
    Gemini,
}

/// Preset hospedado (define `base_url` e formato de listagem; só `kind = "openai"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresetName {
    /// `https://api.openai.com/v1`.
    #[serde(rename = "openai")]
    OpenAi,
    /// `https://openrouter.ai/api/v1`.
    #[serde(rename = "openrouter")]
    OpenRouter,
    /// `https://integrate.api.nvidia.com/v1`.
    #[serde(rename = "nvidia_nim")]
    NvidiaNim,
    /// `https://api.x.ai/v1`.
    #[serde(rename = "xai")]
    Xai,
}

/// Qual API do provider usar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKind {
    /// OpenAI `POST /chat/completions` (padrão de `kind = "openai"`).
    ChatCompletions,
    /// OpenAI `POST /responses`.
    Responses,
    /// Gemini Interactions.
    Interactions,
    /// Gemini Generate Content (padrão de `kind = "gemini"`).
    GenerateContent,
}

/// Referência indireta a uma chave: **somente** o nome de uma variável de ambiente.
/// Nunca guarda o valor (C1/R4 do ADR-016).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRef {
    /// Nome da variável de ambiente (`[A-Za-z_][A-Za-z0-9_]*`).
    pub env: String,
}

impl KeyRef {
    /// Referência à variável `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self { env: name.into() }
    }

    /// Valida o nome sem nunca ecoá-lo (pode ser uma chave colada por engano).
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let ok =
            !self.env.is_empty()
                && self.env.len() <= MAX_ENV_NAME_LEN
                && self.env.chars().enumerate().all(|(i, c)| {
                    c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                })
                && redact_text(&self.env, &[]) == self.env;
        if ok {
            Ok(())
        } else {
            Err(
                "`api_key.env` deve ser o NOME de uma variável de ambiente ([A-Za-z_][A-Za-z0-9_]*)",
            )
        }
    }
}

/// Definição de um provider (somente escopo de usuário, ADR-016 R5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettings {
    /// Qual adapter usar.
    pub kind: ProviderKind,
    /// Preset hospedado (`kind = "openai"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PresetName>,
    /// API do provider; padrão `chat_completions` (openai) / `generate_content` (gemini).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<ApiKind>,
    /// URL base própria (sem credenciais nem query). Exclusivo com `preset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Referência à variável de ambiente com a chave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<KeyRef>,
    /// Opt-in explícito para endpoint em loopback.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_loopback: bool,
    /// Hosts autorizados a resolver para rede privada (opt-in explícito).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_private_hosts: Vec<String>,
    /// Localidade padrão dos modelos deste provider (`local`/`cloud`); sem valor padrão.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locality: Option<Locality>,
}

/// Uma entrada de `llm.models`. A posição na lista é a prioridade (R8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSettings {
    /// Id da entrada (único).
    pub id: String,
    /// Chave do provider em `llm.providers`.
    pub provider: String,
    /// Id do modelo no provider.
    pub model: String,
    /// Tarefas atendidas; vazio = todas.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tasks: BTreeSet<TaskKind>,
    /// Localidade; senão a do provider. Sem valor padrão.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locality: Option<Locality>,
    /// Janela de contexto; senão o catálogo; senão erro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// Custo por 1000 tokens de entrada (micro-unidades). Sem isto, o teto de orçamento não vale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_cost_per_1k_micros: Option<u64>,
    /// Custo por 1000 tokens de saída (micro-unidades).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_cost_per_1k_micros: Option<u64>,
    /// Latência estimada p95.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_p95_ms: Option<u64>,
    /// Capabilities **efetivamente declaradas** pelo usuário (R7); ausente = tudo `Unknown`.
    #[serde(
        default,
        deserialize_with = "deserialize_capabilities",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Capabilities>,
    /// Desabilitado manualmente quando `false`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl ModelSettings {
    /// Entrada mínima habilitada (`tasks` vazio, sem campos opcionais).
    pub fn new(
        id: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            provider: provider.into(),
            model: model.into(),
            tasks: BTreeSet::new(),
            locality: None,
            context_window: None,
            input_cost_per_1k_micros: None,
            output_cost_per_1k_micros: None,
            latency_p95_ms: None,
            capabilities: None,
            enabled: true,
        }
    }

    /// Valida os campos desta entrada (não checa se o provider existe).
    ///
    /// # Errors
    ///
    /// [`SettingsError::InvalidModel`] com o motivo; o valor ofensivo nunca é ecoado.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let bad = |reason: &str| SettingsError::InvalidModel {
            id: clean_token(&self.id),
            reason: reason.to_owned(),
        };
        if !valid_label(&self.id, MAX_LABEL_LEN) {
            return Err(bad("`id` deve ter 1–128 caracteres [A-Za-z0-9._:/-]"));
        }
        if !valid_label(&self.provider, MAX_LABEL_LEN) {
            return Err(bad("`provider` deve ter 1–128 caracteres [A-Za-z0-9._:/-]"));
        }
        if !valid_model_name(&self.model) {
            return Err(bad(
                "`model` deve ter 1–256 caracteres, sem espaço nem controle",
            ));
        }
        if self.context_window == Some(0) {
            return Err(bad("`context_window` deve ser maior que zero"));
        }
        Ok(())
    }
}

/// Seção `llm.*` das configurações.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LlmSettings {
    /// `llm.providers` (somente usuário).
    pub providers: BTreeMap<String, ProviderSettings>,
    /// `llm.models`: a posição é a prioridade.
    pub models: Vec<ModelSettings>,
    /// `llm.privacy` (padrão `any`).
    pub privacy: PrivacyClass,
    /// `llm.budget_micros`.
    pub budget_micros: Option<u64>,
    /// `llm.max_output_tokens`.
    pub max_output_tokens: Option<u32>,
    /// `llm.catalog.ttl_hours` como escrito; veja [`LlmSettings::catalog_ttl_hours`].
    pub catalog_ttl_hours: Option<u32>,
}

impl LlmSettings {
    /// TTL efetivo do catálogo em horas ([`DEFAULT_CATALOG_TTL_HOURS`] se não definido).
    pub fn catalog_ttl_hours(&self) -> u32 {
        self.catalog_ttl_hours.unwrap_or(DEFAULT_CATALOG_TTL_HOURS)
    }
}

/// Configurações já mescladas e validadas.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "FlatSettings", into = "FlatSettings")]
pub struct Settings {
    /// Valor de `$schema` (informativo).
    pub schema: Option<String>,
    /// Seção `llm.*`.
    pub llm: LlmSettings,
}

/// Formato em disco: chaves pontuadas no topo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlatSettings {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    schema: Option<String>,
    #[serde(
        rename = "llm.providers",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    providers: BTreeMap<String, ProviderSettings>,
    #[serde(rename = "llm.models", default, skip_serializing_if = "Vec::is_empty")]
    models: Vec<ModelSettings>,
    #[serde(rename = "llm.privacy", default)]
    privacy: PrivacyClass,
    #[serde(
        rename = "llm.budget_micros",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    budget_micros: Option<u64>,
    #[serde(
        rename = "llm.max_output_tokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    max_output_tokens: Option<u32>,
    #[serde(
        rename = "llm.catalog.ttl_hours",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    catalog_ttl_hours: Option<u32>,
}

impl From<FlatSettings> for Settings {
    fn from(flat: FlatSettings) -> Self {
        Self {
            schema: flat.schema,
            llm: LlmSettings {
                providers: flat.providers,
                models: flat.models,
                privacy: flat.privacy,
                budget_micros: flat.budget_micros,
                max_output_tokens: flat.max_output_tokens,
                catalog_ttl_hours: flat.catalog_ttl_hours,
            },
        }
    }
}

impl From<Settings> for FlatSettings {
    fn from(settings: Settings) -> Self {
        let Settings { schema, llm } = settings;
        Self {
            schema,
            providers: llm.providers,
            models: llm.models,
            privacy: llm.privacy,
            budget_micros: llm.budget_micros,
            max_output_tokens: llm.max_output_tokens,
            catalog_ttl_hours: llm.catalog_ttl_hours,
        }
    }
}

impl Settings {
    /// Constrói e valida a partir do documento mesclado (objeto com chaves pontuadas).
    ///
    /// # Errors
    ///
    /// [`SettingsError::InvalidSettings`] (chave desconhecida, tipo errado…) ou os erros de
    /// [`Settings::validate`]. Nenhum valor do arquivo é ecoado.
    pub fn from_map(map: Map<String, Value>) -> Result<Self, SettingsError> {
        let settings: Self = serde_json::from_value(Value::Object(map)).map_err(|e| {
            SettingsError::InvalidSettings {
                reason: scrub_serde_message(&e.to_string()),
            }
        })?;
        settings.validate()?;
        Ok(settings)
    }

    /// Documento em disco (chaves pontuadas). Campos vazios/padrão são omitidos.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Validação semântica: ids únicos, providers existentes, combinações de campos,
    /// referências de chave e `base_url` sem credenciais. Mensagens nunca ecoam valores.
    ///
    /// # Errors
    ///
    /// [`SettingsError::InvalidProvider`] ou [`SettingsError::InvalidModel`].
    pub fn validate(&self) -> Result<(), SettingsError> {
        for (id, provider) in &self.llm.providers {
            validate_provider(id, provider)?;
        }
        let mut seen = BTreeSet::new();
        for model in &self.llm.models {
            model.validate()?;
            if !seen.insert(model.id.as_str()) {
                return Err(SettingsError::InvalidModel {
                    id: clean_token(&model.id),
                    reason: "`id` duplicado em `llm.models`".into(),
                });
            }
            if !self.llm.providers.contains_key(&model.provider) {
                return Err(SettingsError::InvalidModel {
                    id: clean_token(&model.id),
                    reason: format!(
                        "provider `{}` não está definido em `llm.providers` (arquivo de usuário)",
                        clean_token(&model.provider)
                    ),
                });
            }
        }
        if self.llm.max_output_tokens == Some(0) {
            return Err(SettingsError::InvalidSettings {
                reason: "`llm.max_output_tokens` deve ser maior que zero".into(),
            });
        }
        Ok(())
    }
}

fn validate_provider(id: &str, p: &ProviderSettings) -> Result<(), SettingsError> {
    let bad = |reason: &str| SettingsError::InvalidProvider {
        id: clean_token(id),
        reason: reason.to_owned(),
    };
    if !valid_label(id, MAX_LABEL_LEN) {
        return Err(bad("o id deve ter 1–128 caracteres [A-Za-z0-9._:/-]"));
    }
    if p.preset.is_some() && p.kind != ProviderKind::OpenAi {
        return Err(bad("`preset` só vale para `kind = \"openai\"`"));
    }
    if p.preset.is_some() && p.base_url.is_some() {
        return Err(bad("`preset` e `base_url` são mutuamente exclusivos"));
    }
    match p.kind {
        ProviderKind::OpenAi => {
            if p.preset.is_none() && p.base_url.is_none() {
                return Err(bad("`kind = \"openai\"` exige `preset` ou `base_url`"));
            }
            if !matches!(
                p.api,
                None | Some(ApiKind::ChatCompletions) | Some(ApiKind::Responses)
            ) {
                return Err(bad("`api` de openai: chat_completions ou responses"));
            }
        }
        ProviderKind::Gemini => {
            if !matches!(
                p.api,
                None | Some(ApiKind::Interactions) | Some(ApiKind::GenerateContent)
            ) {
                return Err(bad("`api` de gemini: interactions ou generate_content"));
            }
        }
        ProviderKind::Anthropic => {
            if p.api.is_some() {
                return Err(bad("`api` não se aplica a `kind = \"anthropic\"`"));
            }
        }
    }
    if p.api_key.is_none() && (p.preset.is_some() || p.kind != ProviderKind::OpenAi) {
        return Err(bad(
            "`api_key` ({\"env\": \"NOME\"}) é obrigatório neste provider",
        ));
    }
    if let Some(key) = &p.api_key {
        key.validate().map_err(bad)?;
    }
    if let Some(url) = &p.base_url
        && !plain_base_url(url)
    {
        return Err(bad(
            "`base_url` não pode ter credenciais, query ou fragmento",
        ));
    }
    for host in &p.allow_private_hosts {
        let ok = !host.is_empty()
            && host.len() <= MAX_HOST_LEN
            && host.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']' | '_')
            });
        if !ok {
            return Err(bad("`allow_private_hosts` tem um host inválido"));
        }
    }
    Ok(())
}

/// `true` se a URL não tem `user:pass@`, `?query` nem `#fragmento` (podem carregar segredos).
fn plain_base_url(url: &str) -> bool {
    if url.contains(['?', '#']) {
        return false;
    }
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme.split('/').next().unwrap_or("");
    !authority.contains('@')
}

fn valid_label(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'))
        && redact_text(value, &[]) == value
}

fn valid_model_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MODEL_NAME_LEN
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        && redact_text(value, &[]) == value
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ───────────────────────── capabilities ─────────────────────────

/// Nomes dos campos de [`Capabilities`] (derivados da serialização: não divergem do `kit-llm`).
pub fn capability_names() -> Vec<String> {
    match serde_json::to_value(Capabilities::unknown()) {
        Ok(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn deserialize_capabilities<'de, D>(deserializer: D) -> Result<Option<Capabilities>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(map) = Option::<Map<String, Value>>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let known = capability_names();
    if let Some(unknown) = map.keys().find(|k| !known.contains(k)) {
        return Err(D::Error::custom(format!(
            "capability desconhecida `{}`",
            clean_token(unknown)
        )));
    }
    serde_json::from_value(Value::Object(map))
        .map(Some)
        .map_err(|e| D::Error::custom(scrub_serde_message(&e.to_string())))
}

// ───────────────────────── redação de mensagens ─────────────────────────

/// Token curto e redigido para uso em mensagens (id, nome de campo).
pub(crate) fn clean_token(raw: &str) -> String {
    redact_text(raw, &[])
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect()
}

/// Remove de uma mensagem do `serde`/`serde_json` os valores recebidos: strings entre aspas
/// duplas e o valor de `unknown variant`. Depois aplica `redact_text` e limita o tamanho.
/// Assim, um segredo colado no campo errado não volta numa mensagem de erro.
pub(crate) fn scrub_serde_message(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push_str("\"…\"");
            while let Some(inner) = chars.next() {
                match inner {
                    '\\' => {
                        chars.next();
                    }
                    '"' => break,
                    _ => {}
                }
            }
        } else {
            out.push(c);
        }
    }
    let out = scrub_variant(&out);
    redact_text(&out, &[])
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MESSAGE_CHARS)
        .collect()
}

fn scrub_variant(message: &str) -> String {
    const MARK: &str = "unknown variant `";
    let Some(start) = message.find(MARK) else {
        return message.to_owned();
    };
    let value_start = start + MARK.len();
    let Some(len) = message[value_start..].find('`') else {
        return message.to_owned();
    };
    format!(
        "{}…{}",
        &message[..value_start],
        &message[value_start + len..]
    )
}

// ───────────────────────── JSON Schema ─────────────────────────

fn enum_values<T: Serialize>(variants: &[T]) -> Value {
    Value::Array(
        variants
            .iter()
            .filter_map(|v| serde_json::to_value(v).ok())
            .collect(),
    )
}

/// JSON Schema (draft 2020-12) do arquivo de configurações, escrito à mão (sem `schemars`).
///
/// Cobre os campos e enums do ADR-016. Regras entre campos (preset × `base_url`, `api` por
/// `kind`, providers existentes, `llm.providers` proibido no workspace) são validadas pelo
/// carregador, não pelo schema.
pub fn settings_json_schema() -> Value {
    let capabilities: Map<String, Value> = capability_names()
        .into_iter()
        .map(|name| {
            (
                name,
                json!({"enum": enum_values(&["supported", "unsupported", "unknown"])}),
            )
        })
        .collect();
    let tasks = enum_values(&[
        TaskKind::Quick,
        TaskKind::Deep,
        TaskKind::Code,
        TaskKind::Extraction,
        TaskKind::Judge,
        TaskKind::Other,
    ]);
    let locality = enum_values(&[Locality::Local, Locality::Cloud]);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": SCHEMA_ID,
        "title": "Chieko settings",
        "description": "Configurações do Chieko (ADR-016). Chaves nunca são armazenadas: use {\"env\": \"NOME\"}. `llm.providers` só vale no arquivo de usuário.",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            KEY_SCHEMA: {"type": "string", "description": "Ignorado pelo carregador; aponta para este schema."},
            KEY_PROVIDERS: {
                "description": "Definições de provider. Somente no arquivo de usuário (~/.chieko/settings.json); o carregador recusa esta chave no workspace.",
                "type": "object",
                "propertyNames": {"pattern": "^[A-Za-z0-9._:/-]{1,128}$"},
                "additionalProperties": {"$ref": "#/$defs/provider"}
            },
            KEY_MODELS: {
                "description": "Modelos escolhidos. A posição na lista é a prioridade; a camada superior substitui o array inteiro.",
                "type": "array",
                "items": {"$ref": "#/$defs/model"}
            },
            KEY_PRIVACY: {"enum": enum_values(&[PrivacyClass::Any, PrivacyClass::LocalOnly]), "default": "any"},
            KEY_BUDGET_MICROS: {"type": "integer", "minimum": 0, "description": "Orçamento em micro-unidades (1 USD = 1_000_000)."},
            KEY_MAX_OUTPUT_TOKENS: {"type": "integer", "minimum": 1, "maximum": u32::MAX},
            KEY_CATALOG_TTL_HOURS: {"type": "integer", "minimum": 0, "maximum": u32::MAX, "default": DEFAULT_CATALOG_TTL_HOURS}
        },
        "$defs": {
            "key_ref": {
                "description": "Referência indireta: nome de uma variável de ambiente. Nunca o valor da chave.",
                "type": "object",
                "required": ["env"],
                "additionalProperties": false,
                "properties": {
                    "env": {"type": "string", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$", "maxLength": MAX_ENV_NAME_LEN}
                }
            },
            "provider": {
                "type": "object",
                "required": ["kind"],
                "additionalProperties": false,
                "properties": {
                    "kind": {"enum": enum_values(&[ProviderKind::OpenAi, ProviderKind::Anthropic, ProviderKind::Gemini])},
                    "preset": {"enum": enum_values(&[PresetName::OpenAi, PresetName::OpenRouter, PresetName::NvidiaNim, PresetName::Xai])},
                    "api": {"enum": enum_values(&[ApiKind::ChatCompletions, ApiKind::Responses, ApiKind::Interactions, ApiKind::GenerateContent])},
                    "base_url": {"type": "string", "maxLength": 2048},
                    "api_key": {"$ref": "#/$defs/key_ref"},
                    "allow_loopback": {"type": "boolean", "default": false},
                    "allow_private_hosts": {"type": "array", "items": {"type": "string", "minLength": 1, "maxLength": MAX_HOST_LEN}},
                    "locality": {"enum": locality.clone()}
                }
            },
            "model": {
                "type": "object",
                "required": ["id", "provider", "model"],
                "additionalProperties": false,
                "properties": {
                    "id": {"type": "string", "pattern": "^[A-Za-z0-9._:/-]{1,128}$"},
                    "provider": {"type": "string", "pattern": "^[A-Za-z0-9._:/-]{1,128}$"},
                    "model": {"type": "string", "minLength": 1, "maxLength": MAX_MODEL_NAME_LEN},
                    "tasks": {"type": "array", "uniqueItems": true, "items": {"enum": tasks}},
                    "locality": {"enum": locality},
                    "context_window": {"type": "integer", "minimum": 1, "maximum": u32::MAX},
                    "input_cost_per_1k_micros": {"type": "integer", "minimum": 0},
                    "output_cost_per_1k_micros": {"type": "integer", "minimum": 0},
                    "latency_p95_ms": {"type": "integer", "minimum": 0},
                    "capabilities": {"type": "object", "additionalProperties": false, "properties": capabilities},
                    "enabled": {"type": "boolean", "default": true}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_settings() -> Settings {
        let mut model = ModelSettings::new("main", "anthropic", "claude-x");
        model.tasks.insert(TaskKind::Deep);
        model.locality = Some(Locality::Cloud);
        model.context_window = Some(200_000);
        model.input_cost_per_1k_micros = Some(300);
        model.output_cost_per_1k_micros = Some(1500);
        model.latency_p95_ms = Some(900);
        model.capabilities = Some(Capabilities::text_agent());
        model.enabled = false;
        let provider = ProviderSettings {
            kind: ProviderKind::OpenAi,
            preset: None,
            api: Some(ApiKind::Responses),
            base_url: Some("http://127.0.0.1:1234/v1".into()),
            api_key: Some(KeyRef::new("LOCAL_KEY")),
            allow_loopback: true,
            allow_private_hosts: vec!["gpu.lan".into()],
            locality: Some(Locality::Local),
        };
        let anthropic = ProviderSettings {
            kind: ProviderKind::Anthropic,
            preset: None,
            api: None,
            base_url: None,
            api_key: Some(KeyRef::new("ANTHROPIC_API_KEY")),
            allow_loopback: false,
            allow_private_hosts: vec![],
            locality: None,
        };
        Settings {
            schema: Some("./schema.json".into()),
            llm: LlmSettings {
                providers: BTreeMap::from([
                    ("anthropic".to_owned(), anthropic),
                    ("local".to_owned(), provider),
                ]),
                models: vec![model],
                privacy: PrivacyClass::LocalOnly,
                budget_micros: Some(5),
                max_output_tokens: Some(10),
                catalog_ttl_hours: Some(1),
            },
        }
    }

    fn keys(value: &Value) -> BTreeSet<String> {
        value
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    #[test]
    fn settings_roundtrip_through_dotted_keys() {
        let settings = sample_settings();
        let value = settings.to_value();
        assert!(value.get("llm.models").is_some());
        assert!(value.get("llm.catalog.ttl_hours").is_some());
        let back: Settings = serde_json::from_value(value).unwrap();
        assert_eq!(back, settings);
        back.validate().unwrap();
    }

    #[test]
    fn schema_properties_match_serialized_fields() {
        let schema = settings_json_schema();
        let top = keys(&schema["properties"]);
        assert_eq!(top, keys(&sample_settings().to_value()));
        let settings = sample_settings();
        let model = serde_json::to_value(&settings.llm.models[0]).unwrap();
        assert_eq!(keys(&schema["$defs"]["model"]["properties"]), keys(&model));
        let provider = serde_json::to_value(&settings.llm.providers["local"]).unwrap();
        let mut provider_keys = keys(&provider);
        provider_keys.insert("preset".into());
        assert_eq!(
            keys(&schema["$defs"]["provider"]["properties"]),
            provider_keys
        );
        assert_eq!(
            keys(&schema["$defs"]["model"]["properties"]["capabilities"]["properties"]),
            capability_names().into_iter().collect()
        );
        assert_eq!(schema["$defs"]["key_ref"]["required"], json!(["env"]));
    }

    #[test]
    fn schema_enums_match_serde_names() {
        let schema = settings_json_schema();
        assert_eq!(
            schema["$defs"]["provider"]["properties"]["kind"]["enum"],
            json!(["openai", "anthropic", "gemini"])
        );
        assert_eq!(
            schema["$defs"]["provider"]["properties"]["preset"]["enum"],
            json!(["openai", "openrouter", "nvidia_nim", "xai"])
        );
        assert_eq!(
            schema["$defs"]["model"]["properties"]["tasks"]["items"]["enum"],
            json!(["quick", "deep", "code", "extraction", "judge", "other"])
        );
        assert_eq!(
            schema["properties"][KEY_PRIVACY]["enum"],
            json!(["any", "local_only"])
        );
        assert_eq!(schema["additionalProperties"], json!(false));
        // sem segredo: nenhum campo `api_key` do schema aceita string literal
        assert_eq!(
            schema["$defs"]["provider"]["properties"]["api_key"],
            json!({"$ref": "#/$defs/key_ref"})
        );
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let err = Settings::from_map(serde_json::from_value(json!({"llm.modles": []})).unwrap())
            .unwrap_err();
        assert!(
            matches!(err, SettingsError::InvalidSettings { .. }),
            "{err}"
        );
        let err = Settings::from_map(
            serde_json::from_value(json!({
                "llm.providers": {"a": {"kind": "anthropic", "api_key": {"env": "A_KEY"}}},
                "llm.models": [{"id": "x", "provider": "a", "model": "m", "contex_window": 1}]
            }))
            .unwrap(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("contex_window"), "{err}");
    }

    #[test]
    fn validation_rules() {
        let base = |providers: Value, models: Value| {
            Settings::from_map(
                serde_json::from_value(json!({"llm.providers": providers, "llm.models": models}))
                    .unwrap(),
            )
        };
        let ant = json!({"a": {"kind": "anthropic", "api_key": {"env": "A_KEY"}}});
        assert!(base(ant.clone(), json!([{"id":"x","provider":"a","model":"m"}])).is_ok());
        // provider inexistente
        assert!(matches!(
            base(ant.clone(), json!([{"id":"x","provider":"zz","model":"m"}])),
            Err(SettingsError::InvalidModel { .. })
        ));
        // id duplicado
        assert!(matches!(
            base(
                ant.clone(),
                json!([{"id":"x","provider":"a","model":"m"},{"id":"x","provider":"a","model":"n"}])
            ),
            Err(SettingsError::InvalidModel { .. })
        ));
        // context_window zero
        assert!(matches!(
            base(
                ant.clone(),
                json!([{"id":"x","provider":"a","model":"m","context_window":0}])
            ),
            Err(SettingsError::InvalidModel { .. })
        ));
        // anthropic sem chave; preset + base_url; api incompatível; openai sem endpoint
        for provider in [
            json!({"a": {"kind": "anthropic"}}),
            json!({"a": {"kind": "openai", "preset": "xai", "base_url": "https://x.test/v1", "api_key": {"env": "K"}}}),
            json!({"a": {"kind": "anthropic", "api": "responses", "api_key": {"env": "K"}}}),
            json!({"a": {"kind": "openai", "api_key": {"env": "K"}}}),
            json!({"a": {"kind": "gemini", "api": "responses", "api_key": {"env": "K"}}}),
            json!({"a": {"kind": "openai", "base_url": "https://u:p@x.test/v1"}}),
            json!({"a": {"kind": "openai", "base_url": "https://x.test/v1?key=abc"}}),
        ] {
            assert!(
                matches!(
                    base(provider.clone(), json!([])),
                    Err(SettingsError::InvalidProvider { .. })
                ),
                "{provider}"
            );
        }
        // custom openai local sem chave é permitido
        assert!(
            base(
                json!({"l": {"kind": "openai", "base_url": "http://127.0.0.1:1/v1", "allow_loopback": true}}),
                json!([])
            )
            .is_ok()
        );
    }

    #[test]
    fn key_ref_accepts_only_names_and_never_echoes() {
        assert!(KeyRef::new("OPENAI_API_KEY").validate().is_ok());
        for bad in [
            "",
            "1ABC",
            "A-B",
            "sk-abcdefghijklmnop",
            "AIzaSyABCDEFGHIJKLMNOP",
            "A B",
        ] {
            assert!(KeyRef::new(bad).validate().is_err(), "{bad}");
        }
        let err = Settings::from_map(
            serde_json::from_value(json!({
                "llm.providers": {"a": {"kind": "anthropic", "api_key": {"env": "sk-SECRETSECRETSECRET"}}}
            }))
            .unwrap(),
        )
        .unwrap_err();
        assert!(!format!("{err} {err:?}").contains("SECRETSECRET"));
    }

    #[test]
    fn literal_secret_in_wrong_field_never_appears_in_error() {
        for raw in [
            json!({"llm.providers": {"a": {"kind": "anthropic", "api_key": "sk-ant-LEAKLEAKLEAKLEAK"}}}),
            json!({"llm.providers": {"a": {"kind": "anthropic", "api_key": {"value": "LEAKLEAKLEAKLEAK"}}}}),
            json!({"llm.providers": {"a": {"kind": "LEAKLEAKLEAKLEAK"}}}),
            json!({"llm.models": [{"id": "x", "provider": "a", "model": "m",
                    "capabilities": {"tool_calling": "LEAKLEAKLEAKLEAK"}}]}),
            json!({"llm.privacy": "LEAKLEAKLEAKLEAK"}),
            json!({"llm.budget_micros": "LEAKLEAKLEAKLEAK"}),
        ] {
            let map = serde_json::from_value(raw.clone()).unwrap();
            let err = Settings::from_map(map).unwrap_err();
            let text = format!("{err} {err:?}");
            assert!(!text.contains("LEAKLEAK"), "{raw} => {text}");
        }
    }

    #[test]
    fn scrub_removes_quoted_values() {
        let msg = scrub_serde_message(
            r#"invalid type: string "sk-abc123456789012", expected struct KeyRef"#,
        );
        assert!(!msg.contains("abc123"), "{msg}");
        assert!(msg.contains("expected struct KeyRef"));
        let msg = scrub_serde_message("unknown variant `hunter2hunter2`, expected one of `a`, `b`");
        assert!(!msg.contains("hunter2"), "{msg}");
        assert!(msg.contains("expected one of"));
    }

    #[test]
    fn origin_ordering_and_display() {
        assert!(SettingOrigin::Default < SettingOrigin::User);
        assert!(SettingOrigin::User < SettingOrigin::Workspace);
        assert_eq!(SettingOrigin::Workspace.to_string(), "workspace");
        assert_eq!(
            serde_json::to_value(SettingOrigin::User).unwrap(),
            json!("user")
        );
    }

    #[test]
    fn capability_names_cover_the_kit_llm_matrix() {
        let names = capability_names();
        assert!(names.contains(&"tool_calling".to_owned()));
        assert!(names.contains(&"json_schema_strict".to_owned()));
        assert!(names.len() >= 20, "{names:?}");
    }
}
