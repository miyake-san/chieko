//! Emissor YAML mínimo e **seguro** para o frontmatter.
//!
//! Por que não usar a biblioteca YAML para escrever? Porque o contrato é "o PyYAML precisa
//! reler o que o Rust escreve": um `created_at: 2025-01-01T00:00:00+00:00` **sem aspas** vira
//! `datetime` no PyYAML e quebrava o leitor Python (KB-4). Regra aqui: string só sai sem aspas
//! quando é inequivocamente texto; todo o resto sai entre aspas duplas (escape JSON, que é YAML
//! válido). Estruturas aninhadas saem em *flow style* JSON.

use serde_json::{Map, Value};

/// Palavras que YAML 1.1 (PyYAML) lê como bool/nulo.
const RESERVED: &[&str] = &[
    "true", "false", "null", "yes", "no", "on", "off", "y", "n", "~",
];

pub(crate) fn render_mapping(meta: &Map<String, Value>) -> String {
    let mut out = String::new();
    for (key, value) in meta {
        out.push_str(&scalar_text(key));
        out.push(':');
        match value {
            Value::Array(items) if !items.is_empty() => {
                out.push('\n');
                for item in items {
                    out.push_str("- ");
                    out.push_str(&inline(item));
                    out.push('\n');
                }
            }
            other => {
                out.push(' ');
                out.push_str(&inline(other));
                out.push('\n');
            }
        }
    }
    out
}

fn inline(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => scalar_text(s),
        // JSON é YAML flow válido.
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

fn scalar_text(s: &str) -> String {
    if is_plain_safe(s) {
        s.to_owned()
    } else {
        quote(s)
    }
}

fn quote(s: &str) -> String {
    // `to_string` de uma `Value::String` nunca falha; o fallback evita `unwrap`.
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "'")))
}

fn is_plain_safe(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_alphabetic() {
        return false;
    }
    if s.ends_with(' ') || RESERVED.contains(&s.to_ascii_lowercase().as_str()) {
        return false;
    }
    chars.all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_only_for_unambiguous_text() {
        for ok in ["Rust", "hello world", "snake_case", "a-b", "知恵庫"] {
            assert!(is_plain_safe(ok), "{ok}");
        }
        for bad in [
            "",
            "2025-01-01",
            "2025-01-01T00:00:00+00:00",
            "yes",
            "No",
            "~",
            "a: b",
            "a #b",
            "1",
            "-x",
            "x ",
        ] {
            assert!(!is_plain_safe(bad), "{bad:?}");
        }
    }
}
