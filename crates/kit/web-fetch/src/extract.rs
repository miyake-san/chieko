//! HTML → texto legível, seguindo o contrato do `SourceCollector._parse_html` (handoff 05 §3.2).

use scraper::{ElementRef, Html, Selector, node::Node};
use url::Url;

/// Elementos removidos em **todo** o documento (inclusive aninhados em `main`/`article`).
const DROPPED: &[&str] = &["script", "style", "nav", "footer", "header"];

/// Resultado da extração.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    /// Conteúdo de `<title>`; sem a tag, o host da URL; tag vazia, `""`.
    pub title: String,
    /// `<meta name="author" content="…">`.
    pub author: Option<String>,
    /// Texto: nós de texto aparados, não-vazios, unidos por `\n`.
    pub text: String,
}

/// Extrai título, autor e texto. Raiz do conteúdo: `main`, senão `article`, senão `body`.
///
/// 🔶 O Python usa `html.parser` (leniente); aqui `html5ever` sempre sintetiza `body`, então
/// fragmentos produzem texto onde o Python devolvia `""` (RE-11). Confirmar com o golden.
#[must_use]
pub fn extract_html(html: &str, url: &Url) -> Extracted {
    let doc = Html::parse_document(html);

    let title = select_first(&doc, "title").map_or_else(
        || url.host_str().unwrap_or_default().to_owned(),
        |el| {
            el.text()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("")
        },
    );

    let author = select_first(&doc, r#"meta[name="author"]"#)
        .and_then(|el| el.value().attr("content"))
        .map(str::to_owned);

    let text = ["main", "article", "body"]
        .iter()
        .find_map(|sel| select_first(&doc, sel))
        .map(|root| {
            let mut parts = Vec::new();
            collect_text(root, &mut parts);
            parts.join("\n")
        })
        .unwrap_or_default();

    Extracted {
        title,
        author,
        text,
    }
}

fn select_first<'a>(doc: &'a Html, css: &str) -> Option<ElementRef<'a>> {
    // Seletores constantes: se algum falhasse ao compilar, tratamos como "não encontrado".
    Selector::parse(css)
        .ok()
        .and_then(|sel| doc.select(&sel).next())
}

/// Percorre os filhos de `element` em ordem, pulando subárvores de [`DROPPED`].
fn collect_text(element: ElementRef<'_>, out: &mut Vec<String>) {
    for child in element.children() {
        match child.value() {
            Node::Text(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
            Node::Element(el) if !DROPPED.contains(&el.name()) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_text(child_el, out);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url() -> Url {
        Url::parse("https://exemplo.org/a/b").unwrap()
    }

    #[test]
    fn extracts_title_author_and_main_text() {
        let html = r#"<html><head><title> Meu  Título </title>
            <meta name="author" content="Ada Lovelace"></head>
            <body><nav>menu</nav><header>topo</header>
              <main><h1>Olá</h1><p>Primeiro</p><script>alert(1)</script><footer>rodapé</footer>
              <p> Segundo </p></main><footer>fim</footer></body></html>"#;
        let got = extract_html(html, &url());
        assert_eq!(got.title, "Meu  Título");
        assert_eq!(got.author.as_deref(), Some("Ada Lovelace"));
        assert_eq!(got.text, "Olá\nPrimeiro\nSegundo");
    }

    #[test]
    fn falls_back_to_article_then_body() {
        let article = "<body><p>fora</p><article><p>dentro</p></article></body>";
        assert_eq!(extract_html(article, &url()).text, "dentro");
        let body = "<body><div>a</div><style>x{}</style><div>b</div></body>";
        assert_eq!(extract_html(body, &url()).text, "a\nb");
    }

    #[test]
    fn title_falls_back_to_host_and_empty_tag_is_empty() {
        assert_eq!(extract_html("<body>x</body>", &url()).title, "exemplo.org");
        assert_eq!(
            extract_html("<title></title><body>x</body>", &url()).title,
            ""
        );
    }

    #[test]
    fn drops_nested_elements_everywhere() {
        let html = "<main><nav>n</nav><div><header>h</header>texto</div></main>";
        assert_eq!(extract_html(html, &url()).text, "texto");
    }
}
