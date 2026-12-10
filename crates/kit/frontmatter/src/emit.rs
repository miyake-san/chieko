//! Emissor YAML mínimo e **seguro** para o frontmatter.
//!
//! Por que não usar a biblioteca YAML para escrever? Porque o contrato é "o PyYAML precisa
//! reler o que o Rust escreve": um `created_at: 2025-01-01T00:00:00+00:00` **sem aspas** vira
//! `datetime` no PyYAML e quebrava o leitor Python (KB-4). Regra aqui: string só sai sem aspas
//! quando é inequivocamente texto; todo o resto sai entre aspas duplas (escape JSON, que é YAML
//! válido). Estruturas aninhadas saem em *flow style* JSON.
//!
//! Segurança (Spike 0.6): caracteres que quebram leitores YAML/JSON **devem ser escapados**:
//! - `U+2028` (LINE SEPARATOR) e `U+2029` (PARAGRAPH SEPARATOR) — não são válidos em strings
//!   JSON não-escapadas e o PyYAML falha com `ScannerError`.
//! - `U+007F` (DEL) e C0 (`U+0000–U+001F`) — caracteres de controle ASCII.
//! - C1 (`U+0080–U+009F`) — também escapados por segurança.
//!
//! O escape usa a forma `\uXXXX` (JSON/YAML válido), que o `serde_json::to_string` já faz
//! para controles C0; aqui estendemos para C1, DEL, LS e PS.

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

/// Escapa uma string para YAML/JSON seguro, garantindo que caracteres problemáticos
/// sejam representados como `\uXXXX`.
/// `serde_json::to_string` já escapa C0 (U+0000–U+001F) e `"`/`\`.
/// Aqui adicionamos: C1 (U+0080–U+009F), DEL (U+007F), LS (U+2028), PS (U+2029).
fn quote(s: &str) -> String {
    // Primeiro, o serde_json faz o escape padrão (C0, aspas, backslash).
    let json_escaped =
        serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "'")));
    // Agora substituímos os caracteres que o serde_json NÃO escapa mas que quebram YAML/JSON:
    // U+007F (DEL), U+0080–U+009F (C1), U+2028 (LS), U+2029 (PS).
    // O json_escaped já vem com aspas nas pontas, então operamos no interior.
    let inner = &json_escaped[1..json_escaped.len() - 1];
    let mut out = String::with_capacity(inner.len() + 4);
    for ch in inner.chars() {
        match ch {
            '\u{007f}' => out.push_str("\\u007f"), // DEL
            '\u{0080}'..='\u{009f}' => {
                // C1 controls
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            '\u{2028}' => out.push_str("\\u2028"), // LINE SEPARATOR
            '\u{2029}' => out.push_str("\\u2029"), // PARAGRAPH SEPARATOR
            other => out.push(other),
        }
    }
    format!("\"{out}\"")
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

    #[test]
    fn quote_escapes_del_c1_ls_ps() {
        // DEL (U+007F)
        assert_eq!(quote("\u{007f}"), "\"\\u007f\"");
        // C1 range
        assert_eq!(quote("\u{0080}"), "\"\\u0080\"");
        assert_eq!(quote("\u{009f}"), "\"\\u009f\"");
        // LINE SEPARATOR
        assert_eq!(quote("\u{2028}"), "\"\\u2028\"");
        // PARAGRAPH SEPARATOR
        assert_eq!(quote("\u{2029}"), "\"\\u2029\"");
        // Regular characters still work
        assert_eq!(quote("hello"), "\"hello\"");
        assert_eq!(quote("hello\nworld"), "\"hello\\nworld\"");
        assert_eq!(quote("quote\"here"), "\"quote\\\"here\"");
        assert_eq!(quote("backslash\\here"), "\"backslash\\\\here\"");
    }

    #[test]
    fn roundtrip_through_serde_json_and_back() {
        // Test that the escaped strings can be parsed back by serde_json
        for original in [
            "\u{007f}", // DEL
            "\u{0080}", // C1 start
            "\u{009f}", // C1 end
            "\u{2028}", // LS
            "\u{2029}", // PS
            "hello\u{007f}world\u{2028}test",
            "normal string",
            "with\nnewline",
            "with\"quote",
        ] {
            let escaped = quote(original);
            // Parse back through serde_json
            let parsed: String = serde_json::from_str(&escaped).expect("failed to parse escaped");
            assert_eq!(parsed, original, "roundtrip failed for {:?}", original);
        }
    }

    #[test]
    fn key_with_ls_is_quoted() {
        // key_074 from spikes-report: U+2028 as key should be quoted
        let key = "\u{2028}key";
        assert!(!is_plain_safe(key));
        let quoted = scalar_text(key);
        assert!(quoted.starts_with('"'));
        assert!(quoted.contains("\\u2028"));
    }

    #[test]
    fn value_with_del_is_quoted() {
        // value_075 from spikes-report: DEL in value
        let val = "value\u{007f}here";
        let quoted = scalar_text(val);
        assert!(quoted.starts_with('"'));
        assert!(quoted.contains("\\u007f"));
    }

    #[test]
    fn list_item_with_ps_is_quoted() {
        // item_075 from spikes-report: PS in list item
        let item = "item\u{2029}here";
        let quoted = scalar_text(item);
        assert!(quoted.starts_with('"'));
        assert!(quoted.contains("\\u2029"));
    }
}
