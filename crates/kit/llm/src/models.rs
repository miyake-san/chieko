//! Descoberta de modelos pela API de cada provider (ADR-016 § Decision, "Discovery contract").
//!
//! - [`ModelInfo`] / [`Lifecycle`]: o que uma listagem diz sobre um modelo. Só campos que a API
//!   **declara** para aquele modelo; o resto fica `None`/`Unknown` (ADR-014 R2, esclarecido pela
//!   ADR-016 R7: capability declarada é só *oferecida* na seleção, e só vale depois de gravada nas
//!   configurações do usuário).
//! - [`ModelLister`]: implementado por [`crate::OpenAiWireAdapter`] (`GET {base}/models`; offset no
//!   OpenRouter), [`crate::AnthropicAdapter`] (`GET /models`, `after_id` enquanto `has_more`) e
//!   [`crate::GeminiAdapter`] (`GET /models`, `pageToken`, header `x-goog-api-key`).
//! - Parsers puros por formato ([`parse_openai_models`], [`parse_anthropic_page`],
//!   [`parse_gemini_page`], [`parse_openrouter_models`]), testáveis com fixtures e sem rede.
//!
//! Limites de segurança (endpoint bugado ou hostil): no máximo [`MAX_PAGES`] páginas e
//! [`MAX_MODELS`] modelos; cursor repetido e página que só repete modelos já vistos são erro
//! ([`ProviderError::Protocol`]). Ids com caractere de controle, longos demais ou que parecem chave
//! são descartados. `extra` e `price_hint` passam por [`sanitize_map`]/[`sanitize_value`] no parser e
//! pela redação da chave real do transporte no adapter.
//!
//! Os parsers preenchem `provider` com o nome canônico do formato (`"openai"`, `"anthropic"`,
//! `"gemini"`, `"openrouter"`); o adapter troca pelo próprio [`ProviderId`].

use std::collections::HashSet;
use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::capabilities::{Capabilities, Support};
use crate::error::ProviderError;
use crate::ids::{ModelId, ProviderId};
use crate::secret::{redact_text, sanitize_value};
use crate::util::{get_str, get_u64, unknown_fields};

/// Máximo de páginas buscadas numa listagem. Passar disso com cursor ainda presente é erro.
pub const MAX_PAGES: usize = 20;

/// Máximo de modelos (após filtro e deduplicação) numa listagem. Passar disso é erro.
pub const MAX_MODELS: usize = 5_000;

/// `limit` pedido à Anthropic por página (documentado: 1–1000, padrão 20).
pub(crate) const ANTHROPIC_PAGE_LIMIT: u32 = 1000;

/// `pageSize` pedido ao Gemini por página (documentado: padrão 50, máximo 1000).
pub(crate) const GEMINI_PAGE_SIZE: u32 = 1000;

const MAX_ID_LEN: usize = 256;
const MAX_CURSOR_LEN: usize = 1024;
const MAX_DISPLAY_NAME: usize = 200;

/// Estado de ciclo de vida declarado pelo provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    /// Disponível.
    Active,
    /// Ainda responde, mas tem desligamento anunciado.
    Deprecated,
    /// Desligado.
    Retired,
    /// A listagem não diz (padrão).
    #[default]
    Unknown,
}

impl Lifecycle {
    /// Valor textual (`"active"`, `"deprecated"`, `"retired"`), sem caixa; o resto é `Unknown`.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "active" => Self::Active,
            "deprecated" => Self::Deprecated,
            "retired" => Self::Retired,
            _ => Self::Unknown,
        }
    }
}

/// Um modelo como a listagem do provider o descreve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Provider que listou (o adapter usa o próprio id).
    pub provider: ProviderId,
    /// Id do modelo como é usado nas requisições (Gemini: sem o prefixo `models/`).
    pub id: ModelId,
    /// Nome de exibição, se a API devolver.
    pub display_name: Option<String>,
    /// Janela de entrada: Anthropic `max_input_tokens`, Gemini `inputTokenLimit`, OpenRouter
    /// `context_length`.
    pub context_window: Option<u32>,
    /// Teto de saída: Anthropic `max_tokens`, Gemini `outputTokenLimit`, OpenRouter
    /// `top_provider.max_completion_tokens`.
    pub max_output_tokens: Option<u32>,
    /// Ciclo de vida declarado.
    pub lifecycle: Lifecycle,
    /// Só o que a API declara para este modelo; o resto `Unknown`. **Não** vale para roteamento até
    /// ser gravado nas configurações do usuário (ADR-016 R7).
    pub declared: Capabilities,
    /// Preço como a API devolve (sanitizado). Só sugestão: unidade não confirmada (ADR-016).
    pub price_hint: Option<Value>,
    /// Demais campos da listagem, sanitizados.
    pub extra: Map<String, Value>,
}

impl ModelInfo {
    /// Entrada mínima (tudo `None`/`Unknown`); também serve para entrada manual (ADR-016 R2).
    pub fn new(provider: impl Into<ProviderId>, id: impl Into<ModelId>) -> Self {
        Self {
            provider: provider.into(),
            id: id.into(),
            display_name: None,
            context_window: None,
            max_output_tokens: None,
            lifecycle: Lifecycle::Unknown,
            declared: Capabilities::unknown(),
            price_hint: None,
            extra: Map::new(),
        }
    }
}

/// Provider que sabe listar os próprios modelos.
pub trait ModelLister {
    /// Todos os modelos que a API lista (paginação completa, com [`MAX_PAGES`]/[`MAX_MODELS`]).
    ///
    /// Endpoint OpenAI-compatível sem listagem (HTTP 404) → `ProviderError::Unsupported("listing")`:
    /// o chamador deve oferecer entrada manual.
    fn list_models(&self) -> impl Future<Output = Result<Vec<ModelInfo>, ProviderError>> + Send;
}

// ───────────────────────── parsers puros ─────────────────────────

/// `GET {base}/models` no wire OpenAI (OpenAI, NVIDIA NIM, xAI, servidores compatíveis):
/// `{"object":"list","data":[{"id","object","created","owned_by"}]}`. Não há limites, preço nem
/// capabilities nessa listagem. `shutdown_date` não nulo → [`Lifecycle::Deprecated`].
pub fn parse_openai_models(value: &Value) -> Result<Vec<ModelInfo>, ProviderError> {
    let items = required_array(value, "data", "OpenAI")?;
    Ok(items
        .iter()
        .filter_map(|item| {
            let id = valid_id(item.get("id")?.as_str()?)?;
            let mut info = ModelInfo::new("openai", id);
            if item.get("shutdown_date").is_some_and(|v| !v.is_null()) {
                info.lifecycle = Lifecycle::Deprecated;
            }
            info.extra = unknown_fields(item, &["id"]);
            Some(info)
        })
        .collect())
}

/// Uma página de `GET /v1/models` da Anthropic. Devolve os modelos e o próximo cursor
/// (`last_id` quando `has_more = true`; `None` quando `has_more` é `false` ou ausente).
///
/// Mapeia `display_name`, `max_input_tokens`, `max_tokens`, `lifecycle` (texto) ou
/// `deprecated_at`, e de `capabilities`: `structured_outputs` → `json_schema_strict`,
/// `image_input` → `image_input` (aceita `true`/`false`, `{"supported": bool}` ou
/// `"supported"`/`"unsupported"`). O objeto `capabilities` inteiro fica em `extra`.
pub fn parse_anthropic_page(
    value: &Value,
) -> Result<(Vec<ModelInfo>, Option<String>), ProviderError> {
    let items = required_array(value, "data", "Anthropic")?;
    let models = items.iter().filter_map(anthropic_model).collect();
    let next = match value.get("has_more").and_then(Value::as_bool) {
        Some(true) => Some(valid_cursor(value.get("last_id"), "last_id")?),
        _ => None,
    };
    Ok((models, next))
}

fn anthropic_model(item: &Value) -> Option<ModelInfo> {
    let id = valid_id(item.get("id")?.as_str()?)?;
    let mut info = ModelInfo::new("anthropic", id);
    info.display_name = display_name(item, "display_name");
    info.context_window = get_u32(item, &["max_input_tokens"]);
    info.max_output_tokens = get_u32(item, &["max_tokens"]);
    let stated = get_str(item, &["lifecycle"])
        .or_else(|| get_str(item, &["lifecycle", "status"]))
        .map(Lifecycle::parse)
        .unwrap_or_default();
    info.lifecycle = match stated {
        Lifecycle::Unknown if item.get("deprecated_at").is_some_and(|v| !v.is_null()) => {
            Lifecycle::Deprecated
        }
        other => other,
    };
    if let Some(caps) = item.get("capabilities") {
        info.declared.json_schema_strict = support_of(caps.get("structured_outputs"));
        info.declared.image_input = support_of(caps.get("image_input"));
    }
    info.extra = unknown_fields(
        item,
        &["id", "display_name", "max_input_tokens", "max_tokens"],
    );
    Some(info)
}

/// Uma página de `GET /v1beta/models` do Gemini. Remove o prefixo `models/`, descarta modelos
/// cujo `supportedGenerationMethods` (quando presente) não contém `generateContent` e devolve
/// `nextPageToken` (vazio/ausente = fim). `models` ausente num objeto = página vazia (JSON proto3
/// omite listas vazias).
pub fn parse_gemini_page(value: &Value) -> Result<(Vec<ModelInfo>, Option<String>), ProviderError> {
    if !value.is_object() {
        return Err(ProviderError::Protocol(
            "listagem Gemini não é um objeto JSON".into(),
        ));
    }
    let items = match value.get("models") {
        None => &[][..],
        Some(v) => v.as_array().map(Vec::as_slice).ok_or_else(|| {
            ProviderError::Protocol("listagem Gemini: `models` não é um array".into())
        })?,
    };
    let models = items.iter().filter_map(gemini_model).collect();
    let next = match value.get("nextPageToken") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        other => Some(valid_cursor(other, "nextPageToken")?),
    };
    Ok((models, next))
}

fn gemini_model(item: &Value) -> Option<ModelInfo> {
    let name = item.get("name")?.as_str()?;
    let id = name.strip_prefix("models/")?;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    if let Some(methods) = item
        .get("supportedGenerationMethods")
        .and_then(Value::as_array)
        && !methods.iter().any(|m| m == "generateContent")
    {
        return None;
    }
    let id = valid_id(id)?;
    let mut info = ModelInfo::new("gemini", id);
    info.display_name = display_name(item, "displayName");
    info.context_window = get_u32(item, &["inputTokenLimit"]);
    info.max_output_tokens = get_u32(item, &["outputTokenLimit"]);
    info.extra = unknown_fields(
        item,
        &["name", "displayName", "inputTokenLimit", "outputTokenLimit"],
    );
    Some(info)
}

/// `GET /api/v1/models` do OpenRouter (uma página): `name`, `context_length`,
/// `top_provider.max_completion_tokens`, `pricing` (strings, guardado como `price_hint`) e
/// declarações tiradas de `architecture.{input,output}_modalities` e `supported_parameters`
/// (`tools` → `tool_calling`, `structured_outputs` → `json_schema_strict`, `response_format` →
/// `json_mode`). Ausência não vira `Unsupported`: fica `Unknown`. Modelos cujo
/// `output_modalities` (quando presente) não tem `text` são descartados.
pub fn parse_openrouter_models(value: &Value) -> Result<Vec<ModelInfo>, ProviderError> {
    let items = required_array(value, "data", "OpenRouter")?;
    Ok(items.iter().filter_map(openrouter_model).collect())
}

fn openrouter_model(item: &Value) -> Option<ModelInfo> {
    let id = valid_id(item.get("id")?.as_str()?)?;
    let modalities = |key: &str| {
        item.get("architecture")
            .and_then(|a| a.get(key))
            .and_then(Value::as_array)
    };
    let has =
        |list: Option<&Vec<Value>>, what: &str| list.is_some_and(|l| l.iter().any(|v| v == what));
    let outputs = modalities("output_modalities");
    if outputs.is_some() && !has(outputs, "text") {
        return None;
    }
    let inputs = modalities("input_modalities");
    let params = item.get("supported_parameters").and_then(Value::as_array);
    let declared = |present: bool| {
        if present {
            Support::Supported
        } else {
            Support::Unknown
        }
    };
    let mut info = ModelInfo::new("openrouter", id);
    info.display_name = display_name(item, "name");
    info.context_window = get_u32(item, &["context_length"]);
    info.max_output_tokens = get_u32(item, &["top_provider", "max_completion_tokens"]);
    info.price_hint = item
        .get("pricing")
        .filter(|p| p.is_object())
        .map(sanitize_value);
    info.declared.text_input = declared(has(inputs, "text"));
    info.declared.image_input = declared(has(inputs, "image"));
    info.declared.audio_input = declared(has(inputs, "audio"));
    info.declared.text_output = declared(has(outputs, "text"));
    info.declared.tool_calling = declared(has(params, "tools"));
    info.declared.json_schema_strict = declared(has(params, "structured_outputs"));
    info.declared.json_mode = declared(has(params, "response_format"));
    info.extra = unknown_fields(item, &["id", "name", "context_length", "pricing"]);
    Some(info)
}

// ───────────────────────── helpers ─────────────────────────

fn required_array<'a>(
    value: &'a Value,
    key: &str,
    what: &str,
) -> Result<&'a [Value], ProviderError> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| ProviderError::Protocol(format!("listagem {what} sem o array `{key}`")))
}

/// Id aceitável: não vazio, curto, sem caractere de controle e que não pareça chave.
fn valid_id(id: &str) -> Option<&str> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && !id.chars().any(char::is_control)
        && redact_text(id, &[]) == id;
    ok.then_some(id)
}

/// Cursor de paginação: string não vazia, curta e sem controle. Nunca é ecoado em erros.
fn valid_cursor(value: Option<&Value>, field: &str) -> Result<String, ProviderError> {
    match value.and_then(Value::as_str) {
        Some(c)
            if !c.is_empty() && c.len() <= MAX_CURSOR_LEN && !c.chars().any(char::is_control) =>
        {
            Ok(c.to_owned())
        }
        _ => Err(ProviderError::Protocol(format!(
            "listagem com cursor `{field}` ausente ou inválido"
        ))),
    }
}

fn display_name(item: &Value, key: &str) -> Option<String> {
    let raw = item.get(key)?.as_str()?;
    let text: String = redact_text(raw, &[])
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DISPLAY_NAME)
        .collect();
    (!text.is_empty()).then_some(text)
}

fn get_u32(value: &Value, path: &[&str]) -> Option<u32> {
    get_u64(value, path).and_then(|n| u32::try_from(n).ok())
}

/// `true`/`false`, `{"supported": bool}` ou `"supported"`/`"unsupported"`; o resto é `Unknown`.
fn support_of(value: Option<&Value>) -> Support {
    let flag = match value {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Object(o)) => o.get("supported").and_then(Value::as_bool),
        Some(Value::String(s)) => match s.to_ascii_lowercase().as_str() {
            "supported" => Some(true),
            "unsupported" => Some(false),
            _ => None,
        },
        _ => None,
    };
    match flag {
        Some(true) => Support::Supported,
        Some(false) => Support::Unsupported,
        None => Support::Unknown,
    }
}

/// Query string codificada (`a=1&b=x%2By`).
pub(crate) fn query(pairs: &[(&str, &str)]) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        q.append_pair(k, v);
    }
    q.finish()
}

// ───────────────────────── paginação ─────────────────────────

/// Acumula páginas aplicando [`MAX_PAGES`], [`MAX_MODELS`], cursor repetido e página sem avanço.
#[derive(Debug)]
pub(crate) struct Pager {
    max_pages: usize,
    max_models: usize,
    pages: usize,
    cursors: HashSet<String>,
    seen: HashSet<ModelId>,
    models: Vec<ModelInfo>,
}

impl Pager {
    pub(crate) fn new() -> Self {
        Self {
            max_pages: MAX_PAGES,
            max_models: MAX_MODELS,
            pages: 0,
            cursors: HashSet::new(),
            seen: HashSet::new(),
            models: Vec::new(),
        }
    }

    /// Registra uma página. `Ok(Some(cursor))` = buscar a próxima; `Ok(None)` = fim.
    pub(crate) fn push_page(
        &mut self,
        page: Vec<ModelInfo>,
        next: Option<String>,
    ) -> Result<Option<String>, ProviderError> {
        self.pages += 1;
        let page_len = page.len();
        let mut fresh = 0usize;
        for model in page {
            if self.seen.insert(model.id.clone()) {
                self.models.push(model);
                fresh += 1;
            }
        }
        if self.models.len() > self.max_models {
            return Err(ProviderError::Protocol(format!(
                "listagem excede o limite de {} modelos (MAX_MODELS)",
                self.max_models
            )));
        }
        if let Some(cursor) = &next
            && !self.cursors.insert(cursor.clone())
        {
            return Err(ProviderError::Protocol(
                "cursor de paginação repetido: a listagem não avança".into(),
            ));
        }
        if self.pages > 1 && page_len > 0 && fresh == 0 {
            return Err(ProviderError::Protocol(
                "a paginação não avança: a página só repete modelos já listados".into(),
            ));
        }
        if next.is_some() && self.pages >= self.max_pages {
            return Err(ProviderError::Protocol(format!(
                "listagem excede o limite de {} páginas (MAX_PAGES)",
                self.max_pages
            )));
        }
        Ok(next)
    }

    /// Resultado final: `provider` = id do adapter; descarta ids que contenham o segredo do
    /// transporte e passa `redact` em todo texto restante (nome, preço, `extra`).
    pub(crate) fn finish<F>(self, provider: &ProviderId, redact: F) -> Vec<ModelInfo>
    where
        F: Fn(&str) -> String,
    {
        self.models
            .into_iter()
            .filter(|m| redact(m.id.as_str()) == m.id.as_str())
            .map(|mut m| {
                m.provider = provider.clone();
                m.display_name = m.display_name.map(|s| redact(&s));
                m.price_hint = m.price_hint.map(|v| redact_value(&v, &redact));
                m.extra = m
                    .extra
                    .iter()
                    .map(|(k, v)| (redact(k), redact_value(v, &redact)))
                    .collect();
                m
            })
            .collect()
    }
}

fn redact_value<F: Fn(&str) -> String>(value: &Value, redact: &F) -> Value {
    match value {
        Value::String(s) => Value::String(redact(s)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| redact_value(v, redact)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (redact(k), redact_value(v, redact)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn models(ids: &[&str]) -> Vec<ModelInfo> {
        ids.iter().map(|id| ModelInfo::new("p", *id)).collect()
    }

    fn small(max_pages: usize, max_models: usize) -> Pager {
        Pager {
            max_pages,
            max_models,
            ..Pager::new()
        }
    }

    #[test]
    fn pager_stops_on_missing_cursor_and_dedupes() {
        let mut p = Pager::new();
        assert_eq!(
            p.push_page(models(&["a", "b"]), Some("c1".into())).unwrap(),
            Some("c1".into())
        );
        assert_eq!(p.push_page(models(&["b", "c"]), None).unwrap(), None);
        let out = p.finish(&ProviderId::new("x"), str::to_owned);
        let ids: Vec<&str> = out.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(out.iter().all(|m| m.provider.as_str() == "x"));
    }

    #[test]
    fn pager_rejects_repeated_cursor_without_echoing_it() {
        let mut p = Pager::new();
        p.push_page(models(&["a"]), Some("tok-secreto".into()))
            .unwrap();
        let err = p
            .push_page(models(&["b"]), Some("tok-secreto".into()))
            .unwrap_err();
        assert!(matches!(&err, ProviderError::Protocol(m) if m.contains("repetido")));
        assert!(!err.to_string().contains("tok-secreto"));
    }

    #[test]
    fn pager_enforces_limits() {
        let mut p = small(2, 100);
        p.push_page(models(&["a"]), Some("1".into())).unwrap();
        let err = p.push_page(models(&["b"]), Some("2".into())).unwrap_err();
        assert!(err.to_string().contains("MAX_PAGES"), "{err}");
        // a última página permitida pode terminar a listagem
        let mut p = small(2, 100);
        p.push_page(models(&["a"]), Some("1".into())).unwrap();
        assert_eq!(p.push_page(models(&["b"]), None).unwrap(), None);

        let mut p = small(20, 3);
        p.push_page(models(&["a", "b", "c"]), Some("1".into()))
            .unwrap();
        let err = p.push_page(models(&["d"]), None).unwrap_err();
        assert!(err.to_string().contains("MAX_MODELS"), "{err}");
    }

    #[test]
    fn pager_rejects_page_that_only_repeats_models() {
        let mut p = Pager::new();
        p.push_page(models(&["a", "b"]), Some("0".into())).unwrap();
        let err = p
            .push_page(models(&["a", "b"]), Some("2".into()))
            .unwrap_err();
        assert!(err.to_string().contains("não avança"), "{err}");
    }

    #[test]
    fn finish_drops_ids_with_secret_and_redacts_text() {
        let mut p = Pager::new();
        let mut leaky = ModelInfo::new("p", "ok-model");
        leaky.display_name = Some("eco SEGREDO123".into());
        leaky.extra.insert("d".into(), json!({"k": ["SEGREDO123"]}));
        leaky.price_hint = Some(json!({"prompt": "SEGREDO123"}));
        p.push_page(vec![leaky, ModelInfo::new("p", "x-SEGREDO123")], None)
            .unwrap();
        let out = p.finish(&ProviderId::new("p"), |s| {
            s.replace("SEGREDO123", "[REDACTED]")
        });
        assert_eq!(out.len(), 1);
        let dump = serde_json::to_string(&out).unwrap();
        assert!(!dump.contains("SEGREDO123"), "{dump}");
    }

    #[test]
    fn ids_and_cursors_are_validated() {
        assert_eq!(valid_id("gpt-x"), Some("gpt-x"));
        assert_eq!(valid_id(""), None);
        assert_eq!(valid_id("a\nb"), None);
        assert_eq!(valid_id(&"x".repeat(MAX_ID_LEN + 1)), None);
        assert_eq!(valid_id("sk-abcdefghijklmnop"), None);
        assert!(valid_cursor(Some(&json!("abc")), "c").is_ok());
        assert!(valid_cursor(Some(&json!("")), "c").is_err());
        assert!(valid_cursor(Some(&json!(5)), "c").is_err());
        assert!(valid_cursor(None, "c").is_err());
    }

    #[test]
    fn support_shapes() {
        assert_eq!(support_of(Some(&json!(true))), Support::Supported);
        assert_eq!(
            support_of(Some(&json!({"supported": false}))),
            Support::Unsupported
        );
        assert_eq!(support_of(Some(&json!("supported"))), Support::Supported);
        assert_eq!(support_of(Some(&json!({"beta": true}))), Support::Unknown);
        assert_eq!(support_of(None), Support::Unknown);
    }

    #[test]
    fn query_is_encoded() {
        assert_eq!(
            query(&[("pageSize", "10"), ("pageToken", "a+b/c=&d")]),
            "pageSize=10&pageToken=a%2Bb%2Fc%3D%26d"
        );
    }

    #[test]
    fn lifecycle_serde_is_snake_case() {
        assert_eq!(
            serde_json::to_value(Lifecycle::Deprecated).unwrap(),
            json!("deprecated")
        );
        assert_eq!(Lifecycle::parse(" RETIRED "), Lifecycle::Retired);
        assert_eq!(Lifecycle::parse("beta"), Lifecycle::Unknown);
    }
}
