#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use chieko_article_generator::{ArticleError, ArticleGenerator, ArticleType, generate_outline};
use chieko_core::{KnowledgeItem, Source, Tag};
use chrono::{DateTime, TimeZone, Utc};

fn fixed_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2025, 3, 9, 12, 30, 0).unwrap()
}

fn parity_items() -> Vec<KnowledgeItem> {
    let mut item1 = KnowledgeItem::new("MCP Overview", "A".repeat(320));
    item1.summary = Some("MCP overview".to_owned());
    item1.tags = vec![Tag::new("mcp"), Tag::new("ai")];
    let mut s1 = Source::new("MCP Spec");
    s1.url = Some("https://spec.modelcontextprotocol.io".to_owned());
    s1.author = Some("Anthropic".to_owned());
    s1.published_at = Some(Utc.with_ymd_and_hms(2025, 3, 9, 0, 0, 0).unwrap());
    item1.sources.push(s1);

    let mut item2 = KnowledgeItem::new("Knowledge Graphs", "Intro fallback ".repeat(20));
    item2.summary = None;
    item2.tags = vec![
        Tag::new("kg"),
        Tag {
            name: "mcp".to_owned(),
            color: Some("#fff".to_owned()),
            description: Some("updated".to_owned()),
        },
    ];
    let mut s2 = Source::new("No URL");
    s2.url = None;
    s2.author = None;
    s2.published_at = None;
    item2.sources.push(s2);

    vec![item1, item2]
}

#[test]
fn outlines_match_handoff_06_tables() {
    assert_eq!(
        generate_outline(ArticleType::Technical),
        vec![
            "Introduction",
            "Background & Motivation",
            "Architecture Overview",
            "Implementation Details",
            "Usage Examples",
            "Performance Considerations",
            "Conclusion",
            "References",
        ]
    );
    assert_eq!(
        generate_outline(ArticleType::BlogPost),
        vec![
            "Hook / Opening",
            "Problem Statement",
            "Solution Overview",
            "Deep Dive",
            "Real-World Examples",
            "Key Takeaways",
            "Call to Action",
        ]
    );
    assert_eq!(
        generate_outline(ArticleType::ExecutiveSummary),
        vec![
            "Executive Summary",
            "Key Findings",
            "Recommendations",
            "Next Steps",
        ]
    );
    assert_eq!(
        generate_outline(ArticleType::LinkedInPost),
        vec![
            "Opening Hook",
            "Key Insight",
            "Supporting Points",
            "Call to Action",
        ]
    );
    assert_eq!(
        generate_outline(ArticleType::ResearchReport),
        vec![
            "Abstract",
            "Introduction",
            "Research Questions",
            "Methodology",
            "Findings",
            "Discussion",
            "Conclusion",
            "References",
        ]
    );

    let generator = ArticleGenerator::new();
    assert_eq!(
        generator.generate_outline("ignored", ArticleType::Technical),
        generate_outline(ArticleType::Technical)
    );
}

#[test]
fn article_type_serde_and_from_str_round_trip() {
    for at in ArticleType::ALL {
        let json = serde_json::to_string(&at).unwrap();
        assert_eq!(json, format!("\"{}\"", at.as_str()));
        let parsed: ArticleType = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, at);
        assert_eq!(at.as_str().parse::<ArticleType>().unwrap(), at);
    }
    assert_eq!(
        "nope".parse::<ArticleType>().unwrap_err(),
        ArticleError::InvalidArticleType("nope".to_owned())
    );
}

#[test]
fn populated_articles_match_python_jinja2_byte_for_byte() {
    let generator = ArticleGenerator::new();
    let items = parity_items();
    let now = fixed_now();

    let expected_technical = concat!(
        "---\ntitle: \"MCP Overview & Knowledge Graphs\"\ntype: technical\ndate: 2025-03-09\ntags: [mcp, ai, kg]\n---\n\n",
        "# MCP Overview & Knowledge Graphs\n\n\n",
        "## Introduction\n\n<!-- TODO: Expand this section based on research notes -->\n\nMCP overview\n\n\n\n",
        "## Background & Motivation\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Architecture Overview\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Implementation Details\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Usage Examples\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Performance Considerations\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Conclusion\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## References\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n\n\n",
        "## Source Notes\n\n\n",
        "### MCP Overview\n\nMCP overview...\n\n\n",
        "### Knowledge Graphs\n\n",
        "Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback Intro fallback ...\n\n\n\n\n",
        "## References\n\n\n- [MCP Spec](https://spec.modelcontextprotocol.io)\n\n- [No URL](#)\n",
    );
    let expected_blog = concat!(
        "---\ntitle: \"MCP Overview & Knowledge Graphs\"\ntype: blog_post\ndate: 2025-03-09\ntags: [mcp, ai, kg]\n---\n\n",
        "# MCP Overview & Knowledge Graphs\n\n\n",
        "## Hook / Opening\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Problem Statement\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Solution Overview\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Deep Dive\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Real-World Examples\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Key Takeaways\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Call to Action\n\n<!-- TODO: Write this section -->\n\n",
    );
    let expected_exec = concat!(
        "---\ntitle: \"MCP Overview & Knowledge Graphs — Executive Summary\"\ntype: executive_summary\ndate: 2025-03-09\n---\n\n",
        "# Executive Summary: MCP Overview & Knowledge Graphs\n\nMCP overview\n\n",
        "## Key Findings\n\n\n- **MCP Overview**: MCP overview\n\n- **Knowledge Graphs**: See notes.\n\n\n",
        "## Recommendations\n\n<!-- TODO: Add recommendations -->\n\n",
        "## Next Steps\n\n<!-- TODO: Define next steps -->",
    );
    let expected_linkedin = concat!(
        "---\ntitle: \"MCP Overview & Knowledge Graphs\"\ntype: linkedin_post\ndate: 2025-03-09\n---\n\n",
        "# LinkedIn Post Draft: MCP Overview & Knowledge Graphs\n\n🔑 **MCP Overview & Knowledge Graphs**\n\n",
        "MCP overview\n\nKey insights:\n\n✅ MCP Overview\n\n✅ Knowledge Graphs\n\n\n",
        "What do you think? Share your thoughts below! 👇\n\n#AI #Research #KnowledgeManagement",
    );
    let expected_research = concat!(
        "---\ntitle: \"MCP Overview & Knowledge Graphs\"\ntype: research_report\ndate: 2025-03-09\n---\n\n",
        "# MCP Overview & Knowledge Graphs\n\n## Abstract\n\nMCP overview\n\n\n",
        "## Abstract\n\n<!-- TODO: Expand -->\n\n\n",
        "## Introduction\n\n<!-- TODO: Expand -->\n\n\n",
        "## Research Questions\n\n<!-- TODO: Expand -->\n\n\n",
        "## Methodology\n\n<!-- TODO: Expand -->\n\n\n",
        "## Findings\n\n<!-- TODO: Expand -->\n\n\n",
        "## Discussion\n\n<!-- TODO: Expand -->\n\n\n",
        "## Conclusion\n\n<!-- TODO: Expand -->\n\n\n",
        "## References\n\n<!-- TODO: Expand -->\n\n\n\n",
        "## References\n\n\n- Anthropic (2025). *MCP Spec*. https://spec.modelcontextprotocol.io\n\n- Unknown (n.d.). *No URL*. \n",
    );

    let cases = [
        (ArticleType::Technical, expected_technical),
        (ArticleType::BlogPost, expected_blog),
        (ArticleType::ExecutiveSummary, expected_exec),
        (ArticleType::LinkedInPost, expected_linkedin),
        (ArticleType::ResearchReport, expected_research),
    ];

    for (kind, expected) in cases {
        let article = generator.generate(&items, kind, None, None, now);
        assert_eq!(article.content, expected, "mismatch for {kind}");
        assert_eq!(article.created_at, now);
        assert_eq!(article.sources.len(), 2);
        assert_eq!(
            article
                .tags
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mcp", "ai", "kg"]
        );
        // Última ocorrência de `mcp` sobrescreve os metadados mantendo a 1ª posição (handoff §2).
        assert_eq!(article.tags[0].color.as_deref(), Some("#fff"));
    }
}

#[test]
fn empty_vault_articles_match_python_jinja2_byte_for_byte() {
    let generator = ArticleGenerator::new();
    let now = fixed_now();

    let expected_technical = concat!(
        "---\ntitle: \"Untitled Technical\"\ntype: technical\ndate: 2025-03-09\ntags: []\n---\n\n",
        "# Untitled Technical\n\n\n",
        "## Introduction\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n\n\n",
        "## Background & Motivation\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Architecture Overview\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Implementation Details\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Usage Examples\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Performance Considerations\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## Conclusion\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n",
        "## References\n\n<!-- TODO: Expand this section based on research notes -->\n\n\n\n\n\n\n",
        "## References\n\n",
    );
    let expected_blog = concat!(
        "---\ntitle: \"Untitled Blog Post\"\ntype: blog_post\ndate: 2025-03-09\ntags: []\n---\n\n",
        "# Untitled Blog Post\n\n\n",
        "## Hook / Opening\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Problem Statement\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Solution Overview\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Deep Dive\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Real-World Examples\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Key Takeaways\n\n<!-- TODO: Write this section -->\n\n\n",
        "## Call to Action\n\n<!-- TODO: Write this section -->\n\n",
    );
    let expected_exec = concat!(
        "---\ntitle: \"Untitled Executive Summary — Executive Summary\"\ntype: executive_summary\ndate: 2025-03-09\n---\n\n",
        "# Executive Summary: Untitled Executive Summary\n\n\n\n",
        "## Key Findings\n\n\n\n",
        "## Recommendations\n\n<!-- TODO: Add recommendations -->\n\n",
        "## Next Steps\n\n<!-- TODO: Define next steps -->",
    );
    let expected_linkedin = concat!(
        "---\ntitle: \"Untitled Linkedin Post\"\ntype: linkedin_post\ndate: 2025-03-09\n---\n\n",
        "# LinkedIn Post Draft: Untitled Linkedin Post\n\n🔑 **Untitled Linkedin Post**\n\n\n\n",
        "Key insights:\n\n\n",
        "What do you think? Share your thoughts below! 👇\n\n#AI #Research #KnowledgeManagement",
    );
    let expected_research = concat!(
        "---\ntitle: \"Untitled Research Report\"\ntype: research_report\ndate: 2025-03-09\n---\n\n",
        "# Untitled Research Report\n\n## Abstract\n\n\n\n\n",
        "## Abstract\n\n<!-- TODO: Expand -->\n\n\n",
        "## Introduction\n\n<!-- TODO: Expand -->\n\n\n",
        "## Research Questions\n\n<!-- TODO: Expand -->\n\n\n",
        "## Methodology\n\n<!-- TODO: Expand -->\n\n\n",
        "## Findings\n\n<!-- TODO: Expand -->\n\n\n",
        "## Discussion\n\n<!-- TODO: Expand -->\n\n\n",
        "## Conclusion\n\n<!-- TODO: Expand -->\n\n\n",
        "## References\n\n<!-- TODO: Expand -->\n\n\n\n",
        "## References\n\n",
    );

    for (kind, expected) in [
        (ArticleType::Technical, expected_technical),
        (ArticleType::BlogPost, expected_blog),
        (ArticleType::ExecutiveSummary, expected_exec),
        (ArticleType::LinkedInPost, expected_linkedin),
        (ArticleType::ResearchReport, expected_research),
    ] {
        let article = generator.generate(&[], kind, None, None, now);
        assert_eq!(article.content, expected, "empty mismatch for {kind}");
    }
}

#[test]
fn derives_title_from_first_three_items_and_uses_additional_context() {
    let generator = ArticleGenerator::new();
    let items = vec![
        KnowledgeItem::new("First", "Body one"),
        KnowledgeItem::new("Second", "Body two"),
        KnowledgeItem::new("Third", "Body three"),
        KnowledgeItem::new("Fourth", "Body four"),
    ];
    let article = generator.generate(
        &items,
        ArticleType::LinkedInPost,
        None,
        Some("Custom intro override"),
        fixed_now(),
    );
    assert_eq!(article.title, "First & Second & Third");
    assert!(article.content.contains("Custom intro override"));
    assert!(article.content.contains("✅ First"));
    assert!(article.content.contains("✅ Third"));
    assert!(!article.content.contains("✅ Fourth"));
}

#[test]
fn escapes_hostile_yaml_title_and_truncates_multibyte_utf8_safely() {
    let generator = ArticleGenerator::new();
    let emoji_and_accents = "ação🚀".repeat(90); // 90 * 5 = 450 chars, > 1 byte per char
    let item = KnowledgeItem::new("Título \"hostil\"\nlinha\u{2028}fim", emoji_and_accents);
    let article = generator.generate(&[item], ArticleType::Technical, None, None, fixed_now());

    // Frontmatter YAML válido mesmo com aspas, newline e U+2028 (AG-2).
    assert!(
        article
            .content
            .contains("title: \"Título \\\"hostil\\\"\\nlinha\\u2028fim\""),
        "unexpected frontmatter: {}",
        article.content
    );
    // Sem panic em UTF-8 multibyte nos limites 200 e 300 chars (AG-6).
    let expected_200: String = "ação🚀".repeat(40);
    let expected_300: String = "ação🚀".repeat(60);
    assert!(article.content.contains(&format!("\n{expected_200}\n")));
    assert!(article.content.contains(&format!("\n{expected_300}...\n")));
}
