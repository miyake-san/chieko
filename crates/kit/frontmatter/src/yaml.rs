//! Única fronteira com a biblioteca YAML. Trocar de backend (spike 0.6) só mexe neste arquivo.
//!
//! Tolerância deliberada (KB-4/MCP-4): datas sem aspas **não** viram tipo de data (continuam
//! texto), chaves não-string são convertidas em string e valores especiais (`NaN`, `inf`, tags
//! `!!x`) nunca derrubam a leitura.

use serde_json::{Map, Number, Value};

use crate::FrontmatterError;

/// Lê um bloco YAML e devolve um objeto JSON. Bloco vazio/nulo vira objeto vazio.
pub(crate) fn parse_mapping(src: &str) -> Result<Map<String, Value>, FrontmatterError> {
    let raw: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(src).map_err(|e| FrontmatterError::Yaml(e.to_string()))?;
    match convert(raw) {
        Value::Object(map) => Ok(map),
        Value::Null => Ok(Map::new()),
        other => Err(FrontmatterError::NotAMapping(kind_name(&other))),
    }
}

fn convert(value: serde_yaml_ng::Value) -> Value {
    use serde_yaml_ng::Value as Y;
    match value {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => n
            .as_i64()
            .map(Number::from)
            .or_else(|| n.as_u64().map(Number::from))
            .or_else(|| n.as_f64().and_then(Number::from_f64))
            .map_or_else(|| Value::String(n.to_string()), Value::Number),
        Y::String(s) => Value::String(s),
        Y::Sequence(items) => Value::Array(items.into_iter().map(convert).collect()),
        Y::Mapping(map) => Value::Object(
            map.into_iter()
                .filter_map(|(k, v)| key_to_string(k).map(|k| (k, convert(v))))
                .collect(),
        ),
        Y::Tagged(tagged) => convert(tagged.value),
    }
}

fn key_to_string(key: serde_yaml_ng::Value) -> Option<String> {
    use serde_yaml_ng::Value as Y;
    match key {
        Y::String(s) => Some(s),
        Y::Bool(b) => Some(b.to_string()),
        Y::Number(n) => Some(n.to_string()),
        Y::Null => Some("null".to_owned()),
        Y::Tagged(t) => key_to_string(t.value),
        Y::Sequence(_) | Y::Mapping(_) => None,
    }
}

fn kind_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "número",
        Value::String(_) => "texto",
        Value::Array(_) => "lista",
        Value::Object(_) => "mapa",
    }
}
