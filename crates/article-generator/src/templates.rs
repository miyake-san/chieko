//! Renderizador puro em Rust para os 5 templates de artigo (`handoff-06` §3–4 / D-ag-2).
//!
//! Preserva a estrutura exata de cada template de `.legacy-python/packages/article-generator/templates.py`
//! aplicando as correções de contrato registradas no handoff:
//! - `AG-1`: tags em ordem determinística (recebidas via `IndexMap` em `generator.rs`);
//! - `AG-2`: escape YAML seguro do valor entre aspas no frontmatter (`title`);
//! - `AG-5`: `SourceCtx::year` pré-computado;
//! - `AG-6`: corte de texto em limites de `char` Unicode (nunca em bytes).

use std::fmt::Write as _;

use chieko_core::KnowledgeItem;

use crate::model::{ArticleType, RenderContext};

/// Renderiza o artigo no formato correspondente a `ctx.article_type`.
pub(crate) fn render(ctx: &RenderContext<'_>) -> String {
    match ctx.article_type {
        ArticleType::Technical => render_technical(ctx),
        ArticleType::BlogPost => render_blog_post(ctx),
        ArticleType::ExecutiveSummary => render_executive_summary(ctx),
        ArticleType::LinkedInPost => render_linkedin_post(ctx),
        ArticleType::ResearchReport => render_research_report(ctx),
    }
}

/// Fatiamento Unicode-safe por `char` (`AG-6`). Nunca corta no meio de um code point UTF-8.
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => &text[..idx],
        None => text,
    }
}

/// Retorna a string pronta para ir entre aspas duplas no YAML (`AG-2`), escapando `\`, `"`,
/// controles C0/C1, DEL (`\u{007f}`), LS (`\u{2028}`) e PS (`\u{2029}`).
pub(crate) fn escape_yaml_inner(raw: &str) -> String {
    let json_escaped =
        serde_json::to_string(raw).unwrap_or_else(|_| format!("\"{}\"", raw.replace('"', "'")));
    let inner = &json_escaped[1..json_escaped.len().saturating_sub(1)];
    let mut out = String::with_capacity(inner.len());
    for ch in inner.chars() {
        match ch {
            '\u{007f}' => out.push_str("\\u007f"),
            '\u{0080}'..='\u{009f}' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other => out.push(other),
        }
    }
    out
}

fn non_empty_summary_or<'a>(item: &'a KnowledgeItem, fallback: &'a str) -> &'a str {
    item.summary
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
}

fn render_technical(ctx: &RenderContext<'_>) -> String {
    let mut out = String::new();
    let escaped_title = escape_yaml_inner(ctx.title);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: \"{escaped_title}\"");
    let _ = writeln!(out, "type: technical");
    let _ = writeln!(out, "date: {}", ctx.now_date);
    let _ = writeln!(out, "tags: [{}]", ctx.tags_joined);
    let _ = writeln!(out, "---");
    out.push('\n');
    let _ = writeln!(out, "# {}", ctx.title);
    out.push('\n');

    for section in ctx.outline {
        out.push('\n');
        let _ = writeln!(out, "## {section}");
        out.push('\n');
        out.push_str("<!-- TODO: Expand this section based on research notes -->\n");
        if section == "Introduction" {
            out.push('\n');
            let _ = writeln!(out, "{}", ctx.intro_content);
        }
        out.push_str("\n\n");
    }
    out.push_str("\n\n");

    if !ctx.knowledge_items.is_empty() {
        out.push('\n');
        out.push_str("## Source Notes\n");
        out.push('\n');
        for item in ctx.knowledge_items {
            out.push('\n');
            let _ = writeln!(out, "### {}", item.title);
            out.push('\n');
            let note = non_empty_summary_or(item, truncate_chars(&item.content, 300));
            // AG-3: sufixo `...` mantido para paridade com o template legado.
            let _ = writeln!(out, "{note}...");
            out.push('\n');
        }
        out.push('\n');
    }

    out.push_str("\n\n");
    out.push_str("## References\n");
    out.push('\n');
    for src in &ctx.sources {
        out.push('\n');
        let _ = writeln!(out, "- [{}]({})", src.title, src.url.unwrap_or("#"));
    }
    out
}

fn render_blog_post(ctx: &RenderContext<'_>) -> String {
    let mut out = String::new();
    let escaped_title = escape_yaml_inner(ctx.title);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: \"{escaped_title}\"");
    let _ = writeln!(out, "type: blog_post");
    let _ = writeln!(out, "date: {}", ctx.now_date);
    let _ = writeln!(out, "tags: [{}]", ctx.tags_joined);
    let _ = writeln!(out, "---");
    out.push('\n');
    let _ = writeln!(out, "# {}", ctx.title);
    out.push('\n');

    for section in ctx.outline {
        out.push('\n');
        let _ = writeln!(out, "## {section}");
        out.push('\n');
        out.push_str("<!-- TODO: Write this section -->\n");
        out.push('\n');
    }
    out
}

fn render_executive_summary(ctx: &RenderContext<'_>) -> String {
    let mut out = String::new();
    let escaped_title = escape_yaml_inner(ctx.title);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: \"{escaped_title} — Executive Summary\"");
    let _ = writeln!(out, "type: executive_summary");
    let _ = writeln!(out, "date: {}", ctx.now_date);
    let _ = writeln!(out, "---");
    out.push('\n');
    let _ = writeln!(out, "# Executive Summary: {}", ctx.title);
    out.push('\n');
    let _ = writeln!(out, "{}", ctx.intro_content);
    out.push('\n');
    out.push_str("## Key Findings\n");
    out.push('\n');

    for item in ctx.knowledge_items {
        out.push('\n');
        let finding = non_empty_summary_or(item, "See notes.");
        let _ = writeln!(out, "- **{}**: {}", item.title, finding);
    }

    out.push('\n');
    out.push('\n');
    out.push_str("## Recommendations\n");
    out.push('\n');
    out.push_str("<!-- TODO: Add recommendations -->\n");
    out.push('\n');
    out.push_str("## Next Steps\n");
    out.push('\n');
    out.push_str("<!-- TODO: Define next steps -->");
    out
}

fn render_linkedin_post(ctx: &RenderContext<'_>) -> String {
    let mut out = String::new();
    let escaped_title = escape_yaml_inner(ctx.title);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: \"{escaped_title}\"");
    let _ = writeln!(out, "type: linkedin_post");
    let _ = writeln!(out, "date: {}", ctx.now_date);
    let _ = writeln!(out, "---");
    out.push('\n');
    let _ = writeln!(out, "# LinkedIn Post Draft: {}", ctx.title);
    out.push('\n');
    let _ = writeln!(out, "🔑 **{}**", ctx.title);
    out.push('\n');
    let _ = writeln!(out, "{}", ctx.intro_content);
    out.push('\n');
    out.push_str("Key insights:\n");

    for item in ctx.knowledge_items.iter().take(3) {
        out.push('\n');
        let _ = writeln!(out, "✅ {}", item.title);
    }

    out.push('\n');
    out.push('\n');
    out.push_str("What do you think? Share your thoughts below! 👇\n");
    out.push('\n');
    out.push_str("#AI #Research #KnowledgeManagement");
    out
}

fn render_research_report(ctx: &RenderContext<'_>) -> String {
    let mut out = String::new();
    let escaped_title = escape_yaml_inner(ctx.title);
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "title: \"{escaped_title}\"");
    let _ = writeln!(out, "type: research_report");
    let _ = writeln!(out, "date: {}", ctx.now_date);
    let _ = writeln!(out, "---");
    out.push('\n');
    let _ = writeln!(out, "# {}", ctx.title);
    out.push('\n');
    out.push_str("## Abstract\n");
    out.push('\n');
    let _ = writeln!(out, "{}", ctx.intro_content);
    out.push('\n');

    for section in ctx.outline {
        out.push('\n');
        let _ = writeln!(out, "## {section}");
        out.push('\n');
        out.push_str("<!-- TODO: Expand -->\n");
        out.push('\n');
    }

    out.push_str("\n\n");
    out.push_str("## References\n");
    out.push('\n');

    for src in &ctx.sources {
        out.push('\n');
        let author = src.author.unwrap_or("Unknown");
        let year = src
            .year
            .map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
        let url = src.url.unwrap_or("");
        let _ = writeln!(out, "- {author} ({year}). *{}*. {url}", src.title);
    }
    out
}
