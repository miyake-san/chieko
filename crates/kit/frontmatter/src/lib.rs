//! Markdown com frontmatter YAML — **tolerante na leitura, conservador na escrita**.
//!
//! Leitura ([`parse`]): nunca falha por causa de tipos "esquisitos" (data sem aspas, `tags`
//! escalar, valores nulos); só erra se o YAML for sintaticamente inválido ou não for um mapa.
//! O chamador decide o que fazer **por arquivo** (nunca derrubar a listagem inteira).
//!
//! Escrita ([`render`]): chaves em ordem alfabética (como o PyYAML) e strings ambíguas sempre
//! entre aspas, para que leitores YAML 1.1 não as transformem em datas/bools.
//!
//! ```
//! let doc = kit_frontmatter::parse("---\ntitle: Olá\ntags: rust\n---\n\nCorpo [[Outra nota]]\n")?;
//! assert_eq!(doc.meta["title"], "Olá");
//! assert_eq!(kit_frontmatter::string_list(&doc.meta["tags"]), ["rust"]); // escalar → lista
//! assert_eq!(kit_frontmatter::wikilinks(&doc.body), ["Outra nota"]);
//! # Ok::<(), kit_frontmatter::FrontmatterError>(())
//! ```

mod emit;
mod yaml;

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// Documento Markdown separado em metadados e corpo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    /// Metadados (YAML convertido para JSON). Ordenados por chave.
    pub meta: Map<String, Value>,
    /// Corpo Markdown, sem espaços nas pontas.
    pub body: String,
}

/// Falhas de leitura do frontmatter.
#[derive(Debug, thiserror::Error)]
pub enum FrontmatterError {
    /// YAML sintaticamente inválido.
    #[error("YAML inválido: {0}")]
    Yaml(String),
    /// O frontmatter existe mas não é um mapa (ex.: uma lista).
    #[error("o frontmatter deve ser um mapa, encontrado: {0}")]
    NotAMapping(&'static str),
}

/// Separa e interpreta o frontmatter. Sem bloco de frontmatter, `meta` fica vazio e `body` é o
/// texto inteiro.
///
/// 🔶 O `trim()` do corpo imita o `python-frontmatter`; confirmar contra o golden corpus.
///
/// # Errors
///
/// [`FrontmatterError`] se o bloco existe mas não é um mapa YAML válido.
pub fn parse(input: &str) -> Result<Document, FrontmatterError> {
    match split(input) {
        Some((yaml_src, body)) => Ok(Document {
            meta: yaml::parse_mapping(yaml_src)?,
            body: body.trim().to_owned(),
        }),
        None => Ok(Document {
            meta: Map::new(),
            body: input.trim().to_owned(),
        }),
    }
}

/// Serializa `doc`. Sem metadados, escreve só o corpo.
#[must_use]
pub fn render(doc: &Document) -> String {
    if doc.meta.is_empty() {
        return format!("{}\n", doc.body);
    }
    format!(
        "---\n{}---\n\n{}\n",
        emit::render_mapping(&doc.meta),
        doc.body
    )
}

/// Divide em `(yaml, corpo)`. `None` se não há bloco `---` … `---` (ou `...`) no início.
fn split(input: &str) -> Option<(&str, &str)> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut lines = text.split_inclusive('\n');
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let after_open = text.find('\n')? + 1;
    let mut offset = after_open;
    for line in lines {
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return Some((&text[after_open..offset], &text[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

/// Converte um valor de frontmatter em lista de textos: escalar → `[s]`, nulo → `[]`, lista →
/// itens escalares como texto (números/bools são **stringificados**; mapas/listas aninhadas são
/// ignorados).
#[must_use]
pub fn string_list(value: &Value) -> Vec<String> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(items) => items.iter().filter_map(scalar_string).collect(),
        other => scalar_string(other).into_iter().collect(),
    }
}

fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

static WIKILINK: LazyLock<Regex> = LazyLock::new(|| {
    // Padrão fixo e válido; a alternativa a `expect` seria propagar um erro impossível.
    #[allow(clippy::expect_used)]
    Regex::new(r"\[\[([^\]]+)\]\]").expect("regex de wikilink é constante e válida")
});

/// Captura **bruta** de `[[...]]` (inclui `|alias` e `#heading`; duplicatas e ordem de aparição
/// preservadas), igual ao `re.findall` do Python.
#[must_use]
pub fn wikilinks(body: &str) -> Vec<String> {
    WIKILINK
        .captures_iter(body)
        .map(|c| c[1].to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_basic_document() {
        let doc = parse("---\ntitle: Olá\ntags:\n- a\n- b\n---\n\n# Corpo\n").unwrap();
        assert_eq!(doc.meta["title"], "Olá");
        assert_eq!(doc.meta["tags"], json!(["a", "b"]));
        assert_eq!(doc.body, "# Corpo");
    }

    #[test]
    fn no_frontmatter_means_whole_text_is_body() {
        let doc = parse("# só corpo\n").unwrap();
        assert!(doc.meta.is_empty());
        assert_eq!(doc.body, "# só corpo");
    }

    #[test]
    fn unterminated_frontmatter_is_treated_as_body() {
        let doc = parse("---\ntitle: x\nsem fechamento\n").unwrap();
        assert!(doc.meta.is_empty());
        assert!(doc.body.starts_with("---"));
    }

    #[test]
    fn handles_crlf_bom_and_dots_terminator() {
        let doc = parse("\u{feff}---\r\ntitle: x\r\n...\r\ncorpo\r\n").unwrap();
        assert_eq!(doc.meta["title"], "x");
        assert_eq!(doc.body, "corpo");
    }

    #[test]
    fn empty_frontmatter_is_empty_map() {
        let doc = parse("---\n---\ncorpo").unwrap();
        assert!(doc.meta.is_empty());
        assert_eq!(doc.body, "corpo");
    }

    #[test]
    fn unquoted_dates_stay_text_instead_of_crashing_kb4() {
        let doc =
            parse("---\ndate: 2024-01-01\ncreated_at: 2025-01-01T00:00:00+00:00\n---\n").unwrap();
        assert_eq!(doc.meta["date"], "2024-01-01");
        assert_eq!(doc.meta["created_at"], "2025-01-01T00:00:00+00:00");
    }

    #[test]
    fn tolerates_odd_scalars_and_keys() {
        let doc = parse("---\n1: um\ntrue: sim\nratio: .nan\nobj: !!str x\n---\n").unwrap();
        assert_eq!(doc.meta["1"], "um");
        assert_eq!(doc.meta["true"], "sim");
        assert!(doc.meta["ratio"].is_string(), "NaN não é JSON: vira texto");
        assert_eq!(doc.meta["obj"], "x");
    }

    #[test]
    fn invalid_yaml_and_non_mapping_are_errors() {
        assert!(matches!(
            parse("---\na: [1, 2\n---\n"),
            Err(FrontmatterError::Yaml(_))
        ));
        assert!(matches!(
            parse("---\n- a\n- b\n---\n"),
            Err(FrontmatterError::NotAMapping(_))
        ));
    }

    #[test]
    fn string_list_is_tolerant() {
        assert_eq!(
            string_list(&json!("ai")),
            ["ai"],
            "escalar não itera caracteres"
        );
        assert!(string_list(&Value::Null).is_empty());
        assert_eq!(
            string_list(&json!(["a", 2, true, null, {"x": 1}, ["y"]])),
            ["a", "2", "true"]
        );
    }

    #[test]
    fn wikilinks_are_raw_and_ordered() {
        let body = "x [[A]] y [[B|alias]] z [[A]] [[C#h]] [[ ]]";
        assert_eq!(wikilinks(body), ["A", "B|alias", "A", "C#h", " "]);
        assert!(wikilinks("sem links [x]").is_empty());
    }

    #[test]
    fn render_sorts_keys_and_quotes_ambiguous_strings() {
        let mut meta = Map::new();
        meta.insert("updated_at".into(), json!("2025-01-01T00:00:00+00:00"));
        meta.insert("title".into(), json!("Olá mundo"));
        meta.insert("id".into(), json!("0b1d6c0e-0000-4000-8000-000000000000"));
        meta.insert("tags".into(), json!(["rust", "ai"]));
        meta.insert("empty".into(), json!([]));
        meta.insert("count".into(), json!(3));
        meta.insert("n".into(), json!(1)); // `n` é bool em YAML 1.1: a CHAVE também é citada
        let text = render(&Document {
            meta,
            body: "corpo".into(),
        });

        let expected = "---\ncount: 3\nempty: []\nid: \"0b1d6c0e-0000-4000-8000-000000000000\"\n\"n\": 1\n\
                        tags:\n- rust\n- ai\ntitle: Olá mundo\n\
                        updated_at: \"2025-01-01T00:00:00+00:00\"\n---\n\ncorpo\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn render_then_parse_round_trips_awkward_values() {
        let mut meta = Map::new();
        meta.insert("title".into(), json!("a: b # c \"q\" \\ \n nova linha"));
        meta.insert("yes".into(), json!("no"));
        meta.insert("date".into(), json!("2025-01-01"));
        meta.insert("nested".into(), json!({"k": [1, "x"], "z": null}));
        meta.insert("list".into(), json!(["2025-01-01", "true", {"a": 1}]));
        let doc = Document {
            meta,
            body: "# T\n\nTexto com ---\n\n---\nmais".into(),
        };

        let back = parse(&render(&doc)).unwrap();
        assert_eq!(back, doc);
    }

    #[test]
    fn render_without_meta_is_just_body() {
        assert_eq!(
            render(&Document {
                meta: Map::new(),
                body: "x".into()
            }),
            "x\n"
        );
    }
}
