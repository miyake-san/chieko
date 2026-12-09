//! O que o emissor do `kit-frontmatter` escreve precisa voltar igual em QUALQUER parser — inclusive
//! no PyYAML (YAML 1.1) do legado, que lê `yes`/`on`/`0755`/`1:30`/datas como não-strings.

use kit_frontmatter::{Document, render};
use serde_json::{Map, Value, json};

/// Strings que um parser YAML 1.1 ou 1.2 poderia interpretar como outro tipo, ou que quebram a
/// sintaxe se saírem sem aspas.
pub const NASTY: &[&str] = &[
    "yes",
    "no",
    "on",
    "off",
    "y",
    "n",
    "Yes",
    "NO",
    "On",
    "OFF",
    "null",
    "Null",
    "~",
    "true",
    "False",
    "123",
    "-5",
    "+12",
    "1.5",
    "1e3",
    "1.5e3",
    "1.",
    ".5",
    "0755",
    "0o755",
    "0x1F",
    "0b101",
    "1_000",
    "1:30",
    "190:20:30",
    ".inf",
    "-.inf",
    ".nan",
    "2025-01-01",
    "2025-01-01T00:00:00+00:00",
    "2025-01-01 10:20:30",
    "550e8400-e29b-41d4-a716-446655440000",
    "123e4567-e89b-12d3-a456-426614174000",
    "",
    " ",
    " lead",
    "trail ",
    "a: b",
    "a #b",
    "#c",
    "- x",
    "-",
    "?",
    "? x",
    ":x",
    "[x]",
    "{x}",
    "*a",
    "&a",
    "!t",
    "!!str",
    "@x",
    "`x`",
    "%x",
    "|",
    ">",
    "=",
    "<<",
    "'q'",
    "\"dq\"",
    "it's",
    "a\"b",
    "a\\b",
    "multi\nline",
    "tab\there",
    "emoji 🚀",
    "café",
    "日本語",
    "\u{a0}",
    "\u{2028}",
    "x\u{7f}y",
    "1.10",
    "1.2.3",
    "12e",
    "0x",
    "yes please",
    "no.",
    "key: value: more",
    "---",
    "...",
    "\u{feff}",
    "NaN",
    "Infinity",
];

/// Documentos de teste: um por string "difícil" (como valor e como item de lista) + tipos mistos.
#[must_use]
pub fn corpus() -> Vec<(String, Map<String, Value>)> {
    let mut docs = Vec::new();
    for (i, s) in NASTY.iter().enumerate() {
        let mut as_value = Map::new();
        as_value.insert("title".to_owned(), json!(s));
        docs.push((format!("value_{i:03}"), as_value));
        let mut as_item = Map::new();
        as_item.insert("tags".to_owned(), json!([s, "ok"]));
        docs.push((format!("item_{i:03}"), as_item));
        let mut as_key = Map::new();
        as_key.insert((*s).to_owned(), json!("v"));
        docs.push((format!("key_{i:03}"), as_key));
    }
    let mixed = json!({
        "id": "550e8400-e29b-41d4-a716-446655440000",
        "created_at": "2025-01-01T00:00:00+00:00",
        "tags": ["rust", "mcp"],
        "sources": [{"title": "A", "url": "https://x.example/a?b=c#d", "id": "123e4567-e89b-12d3-a456-426614174000"}],
        "n": 3, "f": 2.5, "b": true, "z": null, "empty_list": [], "empty_map": {},
        "nested": {"a": {"b": ["c", {"d": "yes"}]}},
        "summary": "linha 1\nlinha 2\n",
    });
    if let Value::Object(map) = mixed {
        docs.push(("mixed".to_owned(), map));
    }
    docs
}

/// Renderiza com o emissor real e devolve o texto completo e só o bloco YAML.
#[must_use]
pub fn render_doc(meta: &Map<String, Value>) -> (String, String) {
    let doc = Document {
        meta: meta.clone(),
        body: "corpo".to_owned(),
    };
    let text = render(&doc);
    let yaml: String = text
        .lines()
        .skip(1)
        .take_while(|l| *l != "---")
        .map(|l| format!("{l}\n"))
        .collect();
    (text, yaml)
}
