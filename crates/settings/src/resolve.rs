//! Resolução das configurações para os tipos de execução (ADR-016 § Implementation Plan, passo 2).
//!
//! - [`resolve_candidates`]: `llm.models` → `Vec<kit_router::ModelCandidate>`. A **ordem** da lista
//!   é a prioridade (`priority = índice`); `locality` vem da entrada, senão do provider, **sem
//!   padrão**; `context_window` vem da entrada, senão do catálogo, senão erro explícito.
//!   Preços do catálogo nunca entram (são só sugestão).
//! - [`capability_table`]: `kit_llm::CapabilityTable` por `(provider, model)` apenas com o que
//!   está **escrito** nas configurações; o resto fica `Unknown` (ADR-014 R2 / ADR-016 R7).
//! - [`build_adapter`]/[`build_adapters`]: [`ResolvedAdapter`] (enum de adapters do `kit-llm`,
//!   com o id do provider = chave de `llm.providers`, o mesmo `provider` do candidato).
//!
//! As chaves só são lidas aqui, pelo [`EnvSource`] injetado (padrão: [`ProcessEnv`] →
//! `std::env::var`). Erros citam o **nome** da variável, nunca o valor; `Debug` de nada neste
//! crate contém uma chave (o valor vira `kit_llm::Secret` e entra direto no adapter).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use kit_llm::{
    AnthropicAdapter, AuthScheme, Capabilities, CapabilityTable, GeminiAdapter, GeminiApi,
    HttpConfig, LlmEventStream, LlmProvider, LlmRequest, LlmResponse, ModelId, ModelInfo,
    ModelLister, OpenAiApi, OpenAiListing, OpenAiPreset, OpenAiWireAdapter, ProviderError,
    ProviderId, Secret,
};
use kit_router::{Locality, ModelCandidate};
use serde_json::Value;

use crate::catalog::Catalog;
use crate::schema::{
    ApiKind, KeyRef, PresetName, ProviderKind, ProviderSettings, Settings, SettingsError,
    clean_token,
};

// ───────────────────────── ambiente injetável ─────────────────────────

/// Fonte de variáveis de ambiente. Permite testar sem mutar o `std::env` global.
pub trait EnvSource {
    /// Valor da variável, se existir e for texto válido.
    fn get(&self, name: &str) -> Option<String>;
}

/// Ambiente real do processo (`std::env::var`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// Ambiente em memória (testes, CLI de teste). `Debug` lista só os **nomes**.
#[derive(Clone, Default)]
pub struct MapEnv {
    vars: BTreeMap<String, String>,
}

impl MapEnv {
    /// Cria a partir de pares `(nome, valor)`.
    pub fn new<K, V, I>(vars: I) -> Self
    where
        K: Into<String>,
        V: Into<String>,
        I: IntoIterator<Item = (K, V)>,
    {
        Self {
            vars: vars
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        }
    }
}

impl fmt::Debug for MapEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapEnv")
            .field("names", &self.vars.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl EnvSource for MapEnv {
    fn get(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
}

impl<F> EnvSource for F
where
    F: Fn(&str) -> Option<String>,
{
    fn get(&self, name: &str) -> Option<String> {
        self(name)
    }
}

/// Lê a chave referenciada. Ausente, vazia ou só espaços → [`SettingsError::MissingEnvVar`]
/// (com o **nome**). O valor vai direto para um [`Secret`].
///
/// # Errors
///
/// [`SettingsError::MissingEnvVar`] ou [`SettingsError::InvalidProvider`] se o nome é inválido.
pub fn read_key<E: EnvSource>(env: &E, key: &KeyRef) -> Result<Secret, SettingsError> {
    if key.validate().is_err() {
        return Err(SettingsError::InvalidSettings {
            reason: "`api_key.env` deve ser o nome de uma variável de ambiente".into(),
        });
    }
    match env.get(&key.env).map(|v| v.trim().to_owned()) {
        Some(value) if !value.is_empty() => Ok(Secret::new(value)),
        _ => Err(SettingsError::MissingEnvVar {
            var: key.env.clone(),
        }),
    }
}

// ───────────────────────── candidatos ─────────────────────────

/// `llm.models` → candidatos do roteador, na ordem das configurações.
///
/// `catalog` (opcional) só fornece `context_window` quando a entrada não o define. Preços do
/// catálogo **não** são usados: sem `*_cost_per_1k_micros` escritos, o custo é 0 e o teto de
/// orçamento não vale para o modelo.
///
/// # Errors
///
/// - [`SettingsError::MissingModelField`] se faltar `locality` (entrada e provider) ou
///   `context_window` (entrada e catálogo);
/// - [`SettingsError::InvalidModel`] para provider inexistente, id duplicado ou lista grande demais;
/// - [`SettingsError::Db`] se a consulta ao catálogo falhar.
pub fn resolve_candidates(
    settings: &Settings,
    catalog: Option<&Catalog>,
) -> Result<Vec<ModelCandidate>, SettingsError> {
    settings.validate()?;
    let mut out = Vec::with_capacity(settings.llm.models.len());
    for (index, model) in settings.llm.models.iter().enumerate() {
        let id = clean_token(&model.id);
        let provider = settings.llm.providers.get(&model.provider).ok_or_else(|| {
            SettingsError::InvalidModel {
                id: id.clone(),
                reason: "provider não definido em `llm.providers`".into(),
            }
        })?;
        let locality: Locality = model.locality.or(provider.locality).ok_or(
            SettingsError::MissingModelField {
                id: id.clone(),
                field: "locality",
                hint: "defina `locality` (local|cloud) na entrada ou no provider; não há padrão",
            },
        )?;
        let context_window = match model.context_window {
            Some(n) => n,
            None => match catalog {
                Some(c) => c.context_window(&model.provider, &model.model)?,
                None => None,
            }
            .ok_or(SettingsError::MissingModelField {
                id: id.clone(),
                field: "context_window",
                hint: "defina `context_window` na entrada ou rode `chieko models refresh`",
            })?,
        };
        let priority = u32::try_from(index).map_err(|_| SettingsError::InvalidModel {
            id: id.clone(),
            reason: "lista de modelos grande demais".into(),
        })?;
        out.push(ModelCandidate {
            id: model.id.clone(),
            provider: model.provider.clone(),
            model: model.model.clone(),
            locality,
            priority,
            context_window,
            input_cost_per_1k_micros: model.input_cost_per_1k_micros.unwrap_or(0),
            output_cost_per_1k_micros: model.output_cost_per_1k_micros.unwrap_or(0),
            latency_p95_ms: model.latency_p95_ms.unwrap_or(0),
            tasks: model.tasks.clone(),
            capabilities: model
                .capabilities
                .as_ref()
                .map(supported_names)
                .unwrap_or_default(),
            enabled: model.enabled,
        });
    }
    Ok(out)
}

/// Nomes das capabilities `Supported` (strings livres do `ModelCandidate`), em ordem estável.
fn supported_names(capabilities: &Capabilities) -> BTreeSet<String> {
    match serde_json::to_value(capabilities) {
        Ok(Value::Object(map)) => map
            .into_iter()
            .filter(|(_, v)| v == &Value::String("supported".into()))
            .map(|(k, _)| k)
            .collect(),
        _ => BTreeSet::new(),
    }
}

// ───────────────────────── capabilities ─────────────────────────

/// Tabela `(provider, model) → Capabilities` com **somente** o que as configurações escrevem.
/// Modelos sem `capabilities` não entram: o resultado para eles é tudo `Unknown`.
///
/// # Errors
///
/// [`SettingsError::InvalidModel`] se duas entradas do mesmo `(provider, model)` declaram
/// capabilities diferentes (a escolha silenciosa de uma delas seria ambígua).
pub fn capability_table(settings: &Settings) -> Result<CapabilityTable, SettingsError> {
    table_for(settings, None)
}

fn table_for(settings: &Settings, only: Option<&str>) -> Result<CapabilityTable, SettingsError> {
    let mut seen: BTreeMap<(&str, &str), Capabilities> = BTreeMap::new();
    let mut table = CapabilityTable::new();
    for model in &settings.llm.models {
        let Some(caps) = model.capabilities else {
            continue;
        };
        if only.is_some_and(|p| p != model.provider) {
            continue;
        }
        match seen.get(&(model.provider.as_str(), model.model.as_str())) {
            Some(previous) if previous != &caps => {
                return Err(SettingsError::InvalidModel {
                    id: clean_token(&model.id),
                    reason: "capabilities divergentes para o mesmo (provider, model)".into(),
                });
            }
            Some(_) => continue,
            None => {}
        }
        seen.insert((model.provider.as_str(), model.model.as_str()), caps);
        table = table.declare(model.provider.as_str(), model.model.as_str(), caps);
    }
    Ok(table)
}

// ───────────────────────── adapters ─────────────────────────

/// Adapter já construído para um provider das configurações.
///
/// As variantes são públicas para conversão trivial em `ByokProvider` (mesmas três variantes).
/// Implementa [`LlmProvider`] e [`ModelLister`] delegando ao adapter interno. `Debug` não expõe
/// chaves (os adapters do `kit-llm` redigem o segredo).
#[derive(Debug)]
pub enum ResolvedAdapter {
    /// Wire OpenAI (presets OpenAI/OpenRouter/NIM/xAI ou endpoint próprio).
    OpenAi(OpenAiWireAdapter),
    /// Gemini.
    Gemini(GeminiAdapter),
    /// Anthropic Messages.
    Anthropic(AnthropicAdapter),
}

impl From<OpenAiWireAdapter> for ResolvedAdapter {
    fn from(adapter: OpenAiWireAdapter) -> Self {
        Self::OpenAi(adapter)
    }
}

impl From<GeminiAdapter> for ResolvedAdapter {
    fn from(adapter: GeminiAdapter) -> Self {
        Self::Gemini(adapter)
    }
}

impl From<AnthropicAdapter> for ResolvedAdapter {
    fn from(adapter: AnthropicAdapter) -> Self {
        Self::Anthropic(adapter)
    }
}

impl LlmProvider for ResolvedAdapter {
    fn id(&self) -> ProviderId {
        match self {
            Self::OpenAi(a) => a.id(),
            Self::Gemini(a) => a.id(),
            Self::Anthropic(a) => a.id(),
        }
    }

    fn capabilities(&self, model: &ModelId) -> Capabilities {
        match self {
            Self::OpenAi(a) => a.capabilities(model),
            Self::Gemini(a) => a.capabilities(model),
            Self::Anthropic(a) => a.capabilities(model),
        }
    }

    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError> {
        match self {
            Self::OpenAi(a) => a.complete(request).await,
            Self::Gemini(a) => a.complete(request).await,
            Self::Anthropic(a) => a.complete(request).await,
        }
    }

    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError> {
        match self {
            Self::OpenAi(a) => a.stream(request).await,
            Self::Gemini(a) => a.stream(request).await,
            Self::Anthropic(a) => a.stream(request).await,
        }
    }
}

impl ModelLister for ResolvedAdapter {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        match self {
            Self::OpenAi(a) => a.list_models().await,
            Self::Gemini(a) => a.list_models().await,
            Self::Anthropic(a) => a.list_models().await,
        }
    }
}

/// Constrói o adapter do provider `provider_id`, lendo a chave pelo `env` injetado.
///
/// O id do adapter é `provider_id` (a chave de `llm.providers`), igual ao `provider` dos
/// [`ModelCandidate`]; a [`CapabilityTable`] do adapter contém só as entradas desse provider.
///
/// # Errors
///
/// [`SettingsError::InvalidProvider`] (provider inexistente/inconsistente),
/// [`SettingsError::MissingEnvVar`] (só o nome), [`SettingsError::Provider`] (endpoint
/// recusado pela guarda SSRF, URL inválida…; mensagens já redigidas).
pub fn build_adapter<E: EnvSource>(
    settings: &Settings,
    provider_id: &str,
    env: &E,
) -> Result<ResolvedAdapter, SettingsError> {
    let provider =
        settings
            .llm
            .providers
            .get(provider_id)
            .ok_or_else(|| SettingsError::InvalidProvider {
                id: clean_token(provider_id),
                reason: "não definido em `llm.providers`".into(),
            })?;
    let capabilities = table_for(settings, Some(provider_id))?;
    let key = provider
        .api_key
        .as_ref()
        .map(|key_ref| read_key(env, key_ref))
        .transpose()?;
    let missing_key = || SettingsError::InvalidProvider {
        id: clean_token(provider_id),
        reason: "`api_key` é obrigatório neste provider".into(),
    };

    let adapter = match provider.kind {
        ProviderKind::OpenAi => {
            let api = match provider.api {
                Some(ApiKind::Responses) => OpenAiApi::Responses,
                _ => OpenAiApi::ChatCompletions,
            };
            let (mut config, listing) = match (provider.preset, &provider.base_url) {
                (Some(preset), _) => {
                    let preset = preset_of(preset);
                    (
                        preset.config(key.ok_or_else(missing_key)?),
                        preset.listing(),
                    )
                }
                (None, Some(url)) => {
                    let auth = if key.is_some() {
                        AuthScheme::Bearer
                    } else {
                        AuthScheme::None
                    };
                    (
                        HttpConfig::new(url.clone(), key, auth),
                        OpenAiListing::Plain,
                    )
                }
                (None, None) => return Err(missing_endpoint(provider_id)),
            };
            apply_policy(&mut config, provider);
            ResolvedAdapter::OpenAi(
                OpenAiWireAdapter::new(provider_id, api, &config)?
                    .with_listing(listing)
                    .with_capabilities(capabilities),
            )
        }
        ProviderKind::Anthropic => {
            let mut config = AnthropicAdapter::preset_config(key.ok_or_else(missing_key)?);
            if let Some(url) = &provider.base_url {
                config.base_url = url.clone();
            }
            apply_policy(&mut config, provider);
            ResolvedAdapter::Anthropic(
                AnthropicAdapter::new(provider_id, &config)?.with_capabilities(capabilities),
            )
        }
        ProviderKind::Gemini => {
            let api = match provider.api {
                Some(ApiKind::Interactions) => GeminiApi::Interactions,
                _ => GeminiApi::GenerateContent,
            };
            let url = provider
                .base_url
                .clone()
                .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".to_owned());
            let mut config = HttpConfig::new(
                url,
                Some(key.ok_or_else(missing_key)?),
                AuthScheme::Header("x-goog-api-key".into()),
            );
            apply_policy(&mut config, provider);
            ResolvedAdapter::Gemini(
                GeminiAdapter::new(provider_id, api, &config)?.with_capabilities(capabilities),
            )
        }
    };
    Ok(adapter)
}

/// Adapters de todos os providers referenciados por modelos **habilitados** (providers sem uso
/// não exigem chave). Ordenado pela chave do provider.
///
/// # Errors
///
/// Os de [`build_adapter`], na primeira falha.
pub fn build_adapters<E: EnvSource>(
    settings: &Settings,
    env: &E,
) -> Result<BTreeMap<String, ResolvedAdapter>, SettingsError> {
    let used: BTreeSet<&str> = settings
        .llm
        .models
        .iter()
        .filter(|m| m.enabled)
        .map(|m| m.provider.as_str())
        .collect();
    used.into_iter()
        .map(|id| build_adapter(settings, id, env).map(|adapter| (id.to_owned(), adapter)))
        .collect()
}

fn missing_endpoint(provider_id: &str) -> SettingsError {
    SettingsError::InvalidProvider {
        id: clean_token(provider_id),
        reason: "`kind = \"openai\"` exige `preset` ou `base_url`".into(),
    }
}

fn apply_policy(config: &mut HttpConfig, provider: &ProviderSettings) {
    config.policy.allow_loopback = provider.allow_loopback;
    config.policy.allow_private_hosts = provider.allow_private_hosts.clone();
}

fn preset_of(name: PresetName) -> OpenAiPreset {
    match name {
        PresetName::OpenAi => OpenAiPreset::OpenAi,
        PresetName::OpenRouter => OpenAiPreset::OpenRouter,
        PresetName::NvidiaNim => OpenAiPreset::NvidiaNim,
        PresetName::Xai => OpenAiPreset::Xai,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{LlmSettings, ModelSettings};
    use kit_llm::Support;
    use kit_router::{PrivacyClass, TaskKind};
    use serde_json::json;

    const SECRET: &str = "sk-live-SUPERSECRETVALUE0123456789";

    fn settings(doc: Value) -> Settings {
        Settings::from_map(serde_json::from_value(doc).unwrap()).unwrap()
    }

    fn base_doc() -> Value {
        json!({
            "llm.providers": {
                "anthropic": {"kind": "anthropic", "api_key": {"env": "ANTHROPIC_API_KEY"},
                              "locality": "cloud"},
                "or": {"kind": "openai", "preset": "openrouter", "api_key": {"env": "OR_KEY"}},
                "gem": {"kind": "gemini", "api_key": {"env": "GEMINI_API_KEY"}, "locality": "cloud"},
                "local": {"kind": "openai", "base_url": "http://127.0.0.1:1234/v1",
                          "allow_loopback": true, "locality": "local"}
            },
            "llm.models": [
                {"id": "main", "provider": "anthropic", "model": "claude-x", "context_window": 200000,
                 "tasks": ["judge", "deep"], "input_cost_per_1k_micros": 300,
                 "output_cost_per_1k_micros": 1500, "latency_p95_ms": 900,
                 "capabilities": {"tool_calling": "supported", "json_schema_strict": "supported",
                                  "image_input": "unsupported"}},
                {"id": "spare", "provider": "or", "model": "vendor/some-model", "locality": "cloud",
                 "context_window": 32000, "tasks": ["quick"]},
                {"id": "off", "provider": "local", "model": "tiny", "context_window": 4096, "enabled": false},
                {"id": "gem-1", "provider": "gem", "model": "gemini-x", "context_window": 1000000}
            ]
        })
    }

    fn env() -> MapEnv {
        MapEnv::new([
            ("ANTHROPIC_API_KEY", SECRET),
            ("OR_KEY", "or-key-value-123456"),
            ("GEMINI_API_KEY", "gem-key-value-123456"),
        ])
    }

    // ── candidatos ──

    #[test]
    fn candidates_map_deterministically_with_priority_equal_to_index() {
        let s = settings(base_doc());
        let a = resolve_candidates(&s, None).unwrap();
        let b = resolve_candidates(&s, None).unwrap();
        assert_eq!(a, b, "mesmas configurações → mesmos candidatos");
        let order: Vec<(&str, u32)> = a.iter().map(|c| (c.id.as_str(), c.priority)).collect();
        assert_eq!(order, [("main", 0), ("spare", 1), ("off", 2), ("gem-1", 3)]);

        let main = &a[0];
        assert_eq!(main.provider, "anthropic");
        assert_eq!(main.model, "claude-x");
        assert_eq!(main.locality, Locality::Cloud, "herdada do provider");
        assert_eq!(main.context_window, 200_000);
        assert_eq!(main.input_cost_per_1k_micros, 300);
        assert_eq!(main.output_cost_per_1k_micros, 1500);
        assert_eq!(main.latency_p95_ms, 900);
        assert_eq!(
            main.tasks,
            BTreeSet::from([TaskKind::Deep, TaskKind::Judge])
        );
        assert_eq!(
            main.capabilities,
            BTreeSet::from(["json_schema_strict".to_owned(), "tool_calling".to_owned()]),
            "só as Supported; Unsupported não entra"
        );
        assert!(main.enabled);
        assert_eq!(a[1].locality, Locality::Cloud, "da entrada");
        assert_eq!(a[2].locality, Locality::Local);
        assert!(!a[2].enabled, "desabilitado é preservado");
        assert_eq!(a[2].input_cost_per_1k_micros, 0, "sem preço escrito = 0");
        assert!(a[3].tasks.is_empty() && a[3].capabilities.is_empty());
    }

    #[test]
    fn reordering_models_changes_priorities_only() {
        let mut s = settings(base_doc());
        s.llm.models.reverse();
        let c = resolve_candidates(&s, None).unwrap();
        let order: Vec<&str> = c.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, ["gem-1", "off", "spare", "main"]);
        assert_eq!(
            c.iter().map(|c| c.priority).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn entry_locality_beats_provider_locality() {
        let mut s = settings(base_doc());
        s.llm.models[0].locality = Some(Locality::Local);
        assert_eq!(
            resolve_candidates(&s, None).unwrap()[0].locality,
            Locality::Local
        );
    }

    #[test]
    fn missing_locality_is_an_explicit_error() {
        // "or" não tem locality no provider e a entrada tampouco
        let mut s = settings(base_doc());
        s.llm.models[1].locality = None;
        match resolve_candidates(&s, None).unwrap_err() {
            SettingsError::MissingModelField { id, field, .. } => {
                assert_eq!((id.as_str(), field), ("spare", "locality"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn missing_context_window_is_an_explicit_error_unless_catalog_has_it() {
        let mut s = settings(base_doc());
        s.llm.models[0].context_window = None;
        match resolve_candidates(&s, None).unwrap_err() {
            SettingsError::MissingModelField { id, field, .. } => {
                assert_eq!((id.as_str(), field), ("main", "context_window"));
            }
            other => panic!("{other:?}"),
        }
        // catálogo vazio: continua erro
        let mut catalog = Catalog::open_in_memory().unwrap();
        assert!(matches!(
            resolve_candidates(&s, Some(&catalog)),
            Err(SettingsError::MissingModelField {
                field: "context_window",
                ..
            })
        ));
        // catálogo com o modelo: preenche; preço do catálogo NÃO é usado
        let mut info = ModelInfo::new("x", "claude-x");
        info.context_window = Some(123_456);
        info.price_hint = Some(json!({"prompt": "0.000003", "completion": "0.000015"}));
        catalog
            .refresh_provider("anthropic", &[info], chrono::Utc::now())
            .unwrap();
        let c = resolve_candidates(&s, Some(&catalog)).unwrap();
        assert_eq!(c[0].context_window, 123_456);
        // valor da entrada tem precedência sobre o catálogo
        s.llm.models[0].context_window = Some(10);
        s.llm.models[0].input_cost_per_1k_micros = None;
        s.llm.models[0].output_cost_per_1k_micros = None;
        let c = resolve_candidates(&s, Some(&catalog)).unwrap();
        assert_eq!(c[0].context_window, 10);
        assert_eq!(
            (
                c[0].input_cost_per_1k_micros,
                c[0].output_cost_per_1k_micros
            ),
            (0, 0)
        );
    }

    #[test]
    fn unknown_provider_is_refused() {
        let s = Settings {
            schema: None,
            llm: LlmSettings {
                models: vec![ModelSettings::new("x", "ghost", "m")],
                ..LlmSettings::default()
            },
        };
        assert!(matches!(
            resolve_candidates(&s, None),
            Err(SettingsError::InvalidModel { .. })
        ));
    }

    #[test]
    fn candidates_feed_the_router_policy() {
        use kit_router::{RouteContext, RoutePolicy};
        let s = settings(base_doc());
        let context = RouteContext {
            task: TaskKind::Deep,
            privacy: PrivacyClass::Any,
            estimated_input_tokens: 100,
            max_output_tokens: 100,
            budget_remaining_micros: None,
            max_latency_ms: None,
            required_capabilities: BTreeSet::from(["tool_calling".to_owned()]),
            candidates: resolve_candidates(&s, None).unwrap(),
            cooldowns: vec![],
            history: vec![],
            now_ms: 0,
        };
        let decision = RoutePolicy::v1().decide(&context).unwrap();
        assert_eq!(decision.candidate.id, "main");
    }

    // ── capabilities ──

    #[test]
    fn capability_table_has_only_what_is_written() {
        let s = settings(base_doc());
        let table = capability_table(&s).unwrap();
        let caps = table.get(&ProviderId::new("anthropic"), &ModelId::new("claude-x"));
        assert_eq!(caps.tool_calling, Support::Supported);
        assert_eq!(caps.json_schema_strict, Support::Supported);
        assert_eq!(caps.image_input, Support::Unsupported);
        assert_eq!(caps.json_mode, Support::Unknown, "não escrito = Unknown");
        // modelo sem `capabilities` e outro provider: tudo Unknown (sem curinga nem inferência)
        assert_eq!(
            table.get(&ProviderId::new("or"), &ModelId::new("vendor/some-model")),
            Capabilities::unknown()
        );
        assert_eq!(
            table.get(&ProviderId::new("anthropic"), &ModelId::new("outro")),
            Capabilities::unknown()
        );
    }

    #[test]
    fn conflicting_capabilities_for_same_provider_model_are_an_error() {
        let mut s = settings(base_doc());
        let mut other = ModelSettings::new("main2", "anthropic", "claude-x");
        other.capabilities = Some(Capabilities::text_agent());
        s.llm.models.push(other);
        assert!(matches!(
            capability_table(&s),
            Err(SettingsError::InvalidModel { .. })
        ));
        // iguais não conflitam
        s.llm.models[4].capabilities = s.llm.models[0].capabilities;
        assert!(capability_table(&s).is_ok());
    }

    // ── adapters ──

    #[test]
    fn adapters_are_built_for_enabled_used_providers_only() {
        let s = settings(base_doc());
        let adapters = build_adapters(&s, &env()).unwrap();
        // "local" só tem modelo desabilitado → não é construído
        let names: Vec<&str> = adapters.keys().map(String::as_str).collect();
        assert_eq!(names, ["anthropic", "gem", "or"]);
        assert!(matches!(
            adapters["anthropic"],
            ResolvedAdapter::Anthropic(_)
        ));
        assert!(matches!(adapters["gem"], ResolvedAdapter::Gemini(_)));
        assert!(matches!(adapters["or"], ResolvedAdapter::OpenAi(_)));
        for (key, adapter) in &adapters {
            assert_eq!(
                adapter.id().as_str(),
                key,
                "id do adapter = chave do provider"
            );
        }
        // capabilities do adapter vêm das configurações
        let caps = adapters["anthropic"].capabilities(&ModelId::new("claude-x"));
        assert_eq!(caps.tool_calling, Support::Supported);
        assert_eq!(
            adapters["or"].capabilities(&ModelId::new("vendor/some-model")),
            Capabilities::unknown()
        );
    }

    #[test]
    fn custom_openai_without_key_uses_no_auth_and_requires_loopback_opt_in() {
        let s = settings(base_doc());
        let adapter = build_adapter(&s, "local", &MapEnv::default()).unwrap();
        assert!(matches!(adapter, ResolvedAdapter::OpenAi(_)));
        // sem allow_loopback a guarda SSRF recusa o endpoint
        let mut closed = s.clone();
        if let Some(p) = closed.llm.providers.get_mut("local") {
            p.allow_loopback = false;
        }
        assert!(matches!(
            build_adapter(&closed, "local", &MapEnv::default()),
            Err(SettingsError::Provider(_))
        ));
    }

    #[test]
    fn missing_env_var_error_names_the_variable_only() {
        let s = settings(base_doc());
        let only_other = MapEnv::new([("OR_KEY", "or-key-value-123456")]);
        let err = build_adapter(&s, "anthropic", &only_other).unwrap_err();
        match &err {
            SettingsError::MissingEnvVar { var } => assert_eq!(var, "ANTHROPIC_API_KEY"),
            other => panic!("{other:?}"),
        }
        let text = format!("{err} / {err:?}");
        assert!(text.contains("ANTHROPIC_API_KEY"));
        assert!(!text.contains("or-key-value"), "{text}");
        // vazio ou só espaços também conta como ausente
        for blank in ["", "   \n"] {
            let env = MapEnv::new([("ANTHROPIC_API_KEY", blank)]);
            assert!(matches!(
                build_adapter(&s, "anthropic", &env),
                Err(SettingsError::MissingEnvVar { .. })
            ));
        }
    }

    #[test]
    fn unknown_provider_adapter_is_refused() {
        let s = settings(base_doc());
        assert!(matches!(
            build_adapter(&s, "ghost", &env()),
            Err(SettingsError::InvalidProvider { .. })
        ));
    }

    #[test]
    fn debug_and_errors_never_expose_the_key() {
        let s = settings(base_doc());
        let adapters = build_adapters(&s, &env()).unwrap();
        let dump = format!(
            "{adapters:?} {:?} {s:?} {:?}",
            env(),
            KeyRef::new("ANTHROPIC_API_KEY")
        );
        for secret in [SECRET, "or-key-value-123456", "gem-key-value-123456"] {
            assert!(!dump.contains(secret), "Debug vazou {secret}");
        }
        assert!(
            dump.contains("ANTHROPIC_API_KEY"),
            "o nome da variável pode aparecer"
        );
        assert!(!dump.contains("SUPERSECRET"));
        let secret = read_key(&env(), &KeyRef::new("ANTHROPIC_API_KEY")).unwrap();
        assert!(!format!("{secret:?}").contains("SUPERSECRET"));
    }

    #[test]
    fn ssrf_guard_error_does_not_leak_url_or_key() {
        let doc = json!({
            "llm.providers": {"p": {"kind": "openai", "base_url": "https://169.254.169.254/v1",
                                    "api_key": {"env": "K"}}},
            "llm.models": []
        });
        let s = settings(doc);
        let err = build_adapter(&s, "p", &MapEnv::new([("K", SECRET)])).unwrap_err();
        assert!(
            matches!(
                err,
                SettingsError::Provider(ProviderError::Blocked(_))
                    | SettingsError::Provider(ProviderError::Config(_))
            ),
            "{err:?}"
        );
        let text = format!("{err} {err:?}");
        assert!(
            !text.contains("SUPERSECRET") && !text.contains("169.254"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn trait_delegation_does_not_leak_the_key_on_transport_failure() {
        // porta fechada em loopback: a requisição falha; o erro não pode conter a chave
        let doc = json!({
            "llm.providers": {"p": {"kind": "openai", "base_url": "http://127.0.0.1:1/v1",
                                    "allow_loopback": true, "api_key": {"env": "K"},
                                    "locality": "local"}},
            "llm.models": [{"id": "m", "provider": "p", "model": "x", "context_window": 10,
                            "capabilities": {"text_input": "supported", "text_output": "supported"}}]
        });
        let s = settings(doc);
        let adapter = build_adapter(&s, "p", &MapEnv::new([("K", SECRET)])).unwrap();
        let err = adapter.list_models().await.unwrap_err();
        assert!(!format!("{err} {err:?}").contains("SUPERSECRET"));
        let err = adapter
            .complete(LlmRequest::user("x", "oi"))
            .await
            .unwrap_err();
        assert!(!format!("{err} {err:?}").contains("SUPERSECRET"));
    }

    #[test]
    fn closure_env_source_works() {
        let env = |name: &str| (name == "K").then(|| "v".to_owned());
        assert_eq!(read_key(&env, &KeyRef::new("K")).unwrap().expose(), "v");
        assert!(matches!(
            read_key(&env, &KeyRef::new("OTHER")),
            Err(SettingsError::MissingEnvVar { .. })
        ));
        // o ambiente real do processo também funciona como fonte (variável quase certamente ausente)
        assert!(
            ProcessEnv
                .get("CHIEKO_SETTINGS_TEST_SURELY_UNSET_VAR")
                .is_none()
        );
    }
}
