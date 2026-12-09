//! Helpers JSON compartilhados pelos adapters.

use serde_json::{Map, Value};

use crate::secret::sanitize_map;
use crate::types::{ContentPart, MediaSource, Usage};

/// `u64` em um caminho aninhado.
pub(crate) fn get_u64(value: &Value, path: &[&str]) -> Option<u64> {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key)?;
    }
    cur.as_u64()
}

/// `&str` em um caminho aninhado.
pub(crate) fn get_str<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key)?;
    }
    cur.as_str()
}

/// Campos de topo fora de `known`, sanitizados (sem chaves/valores sensíveis).
pub(crate) fn unknown_fields(value: &Value, known: &[&str]) -> Map<String, Value> {
    let Some(map) = value.as_object() else {
        return Map::new();
    };
    let filtered: Map<String, Value> = map
        .iter()
        .filter(|(k, _)| !known.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    sanitize_map(&filtered)
}

/// Mescla `extra` do chamador sem sobrescrever campos já gerados.
pub(crate) fn merge_extra(body: &mut Map<String, Value>, extra: &Map<String, Value>) {
    for (k, v) in extra {
        body.entry(k.clone()).or_insert_with(|| v.clone());
    }
}

/// `data:<mime>;base64,<dados>` ou a URI original.
pub(crate) fn media_url(mime: &str, source: &MediaSource) -> String {
    match source {
        MediaSource::Base64 { data } => format!("data:{mime};base64,{data}"),
        MediaSource::Uri { uri } => uri.clone(),
    }
}

/// Texto de uma parte, se for `Text`.
pub(crate) fn as_text(part: &ContentPart) -> Option<&str> {
    match part {
        ContentPart::Text { text } => Some(text),
        _ => None,
    }
}

/// `Usage` com todos os campos vazios?
pub(crate) fn usage_or_none(usage: Usage) -> Option<Usage> {
    (usage != Usage::default()).then_some(usage)
}
