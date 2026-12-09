//! Segredos que nunca aparecem em `Debug`, logs ou mensagens de erro.

use std::fmt;

use serde_json::{Map, Value};

/// Texto sensível. `Debug` mostra `[REDACTED]`; não implementa `Display` nem `Serialize`.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// Embrulha um segredo.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Acesso ao valor — usar apenas ao montar o header de autenticação.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

const MASK: &str = "[REDACTED]";
const PREFIXES: [&str; 5] = ["sk-", "AIza", "xai-", "nvapi-", "gsk_"];

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
}

/// Remove segredos conhecidos e padrões comuns de chave (`sk-…`, `AIza…`, `Bearer …`) de um texto.
pub fn redact_text(input: &str, secrets: &[&str]) -> String {
    let mut text = input.to_owned();
    for secret in secrets.iter().filter(|s| s.len() >= 4) {
        text = text.replace(secret, MASK);
    }
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let mut prev_token_was_bearer = false;
    let flush = |token: &mut String, out: &mut String, prev_bearer: &mut bool| {
        if token.is_empty() {
            return;
        }
        let looks_key = token.len() >= 12 && PREFIXES.iter().any(|p| token.starts_with(p));
        if looks_key || *prev_bearer {
            out.push_str(MASK);
        } else {
            out.push_str(token);
        }
        *prev_bearer = token.eq_ignore_ascii_case("bearer");
        token.clear();
    };
    for c in text.chars() {
        if is_token_char(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut out, &mut prev_token_was_bearer);
            if !c.is_whitespace() {
                prev_token_was_bearer = false;
            }
            out.push(c);
        }
    }
    flush(&mut token, &mut out, &mut prev_token_was_bearer);
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "authorization"
            | "api_key"
            | "apikey"
            | "x-api-key"
            | "x-goog-api-key"
            | "secret"
            | "password"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "cookie"
            | "set-cookie"
            | "bearer"
    ) || k.ends_with("_secret")
        || k.ends_with("_password")
        || k.ends_with("_api_key")
}

/// Copia um JSON removendo chaves sensíveis e mascarando padrões de chave em strings.
/// Usado antes de guardar campos desconhecidos em `extra`.
pub fn sanitize_value(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_text(s, &[])),
        Value::Array(items) => Value::Array(items.iter().map(sanitize_value).collect()),
        Value::Object(map) => Value::Object(sanitize_map(map)),
        other => other.clone(),
    }
}

/// Versão de [`sanitize_value`] para objetos.
pub fn sanitize_map(map: &Map<String, Value>) -> Map<String, Value> {
    map.iter()
        .filter(|(k, _)| !is_sensitive_key(k))
        .map(|(k, v)| (k.clone(), sanitize_value(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn debug_never_shows_value() {
        let s = Secret::new("sk-supersecretvalue123");
        assert!(!format!("{s:?}").contains("supersecret"));
    }

    #[test]
    fn redacts_known_and_pattern_keys() {
        let out = redact_text(
            "bad key AIzaSyA1234567890abcdef and sk-proj-abcdefghijkl, Bearer abc.def; mine=hunter2hunter2",
            &["hunter2hunter2"],
        );
        assert!(!out.contains("AIzaSy"));
        assert!(!out.contains("sk-proj"));
        assert!(!out.contains("abc.def"));
        assert!(!out.contains("hunter2"));
        assert!(out.contains("bad key"));
    }

    #[test]
    fn plain_words_survive() {
        assert_eq!(
            redact_text("sk is short, task-force ok", &[]),
            "sk is short, task-force ok"
        );
    }

    #[test]
    fn sanitize_drops_sensitive_keys_recursively() {
        let v = json!({"a": 1, "api_key": "x", "n": {"Authorization": "Bearer zzz", "ok": "sk-abcdefghijklmnop"}});
        let out = sanitize_value(&v);
        assert_eq!(out, json!({"a": 1, "n": {"ok": "[REDACTED]"}}));
    }
}
