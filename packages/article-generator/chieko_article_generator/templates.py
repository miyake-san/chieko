"""Jinja2-based template engine for article generation."""

from __future__ import annotations

from chieko_core.models import ArticleType, KnowledgeItem

TEMPLATES: dict[ArticleType, str] = {
    ArticleType.TECHNICAL: """\
---
title: "{{ title }}"
type: technical
date: {{ now }}
tags: [{{ tags }}]
---

# {{ title }}

{% for section in outline %}
## {{ section }}

<!-- TODO: Expand this section based on research notes -->
{% if section == "Introduction" %}
{{ intro_content }}
{% endif %}

{% endfor %}

{% if knowledge_items %}
## Source Notes

{% for item in knowledge_items %}
### {{ item.title }}

{{ item.summary or item.content[:300] }}...

{% endfor %}
{% endif %}

## References

{% for source in sources %}
- [{{ source.title }}]({{ source.url or "#" }})
{% endfor %}
""",
    ArticleType.BLOG_POST: """\
---
title: "{{ title }}"
type: blog_post
date: {{ now }}
tags: [{{ tags }}]
---

# {{ title }}

{% for section in outline %}
## {{ section }}

<!-- TODO: Write this section -->

{% endfor %}
""",
    ArticleType.EXECUTIVE_SUMMARY: """\
---
title: "{{ title }} — Executive Summary"
type: executive_summary
date: {{ now }}
---

# Executive Summary: {{ title }}

{{ intro_content }}

## Key Findings

{% for item in knowledge_items %}
- **{{ item.title }}**: {{ item.summary or "See notes." }}
{% endfor %}

## Recommendations

<!-- TODO: Add recommendations -->

## Next Steps

<!-- TODO: Define next steps -->
""",
    ArticleType.LINKEDIN_POST: """\
---
title: "{{ title }}"
type: linkedin_post
date: {{ now }}
---

# LinkedIn Post Draft: {{ title }}

🔑 **{{ title }}**

{{ intro_content }}

Key insights:
{% for item in knowledge_items[:3] %}
✅ {{ item.title }}
{% endfor %}

What do you think? Share your thoughts below! 👇

#AI #Research #KnowledgeManagement
""",
    ArticleType.RESEARCH_REPORT: """\
---
title: "{{ title }}"
type: research_report
date: {{ now }}
---

# {{ title }}

## Abstract

{{ intro_content }}

{% for section in outline %}
## {{ section }}

<!-- TODO: Expand -->

{% endfor %}

## References

{% for source in sources %}
- {{ source.author or "Unknown" }} ({{ source.published_at.year if source.published_at else "n.d." }}). *{{ source.title }}*. {{ source.url or "" }}
{% endfor %}
""",
}


class TemplateEngine:
    """Renders article templates using Jinja2."""

    def render(
        self,
        article_type: ArticleType,
        title: str,
        outline: list[str],
        knowledge_items: list[KnowledgeItem],
        additional_context: str | None = None,
    ) -> str:
        """Render a template for the given article type."""
        from datetime import UTC, datetime

        import jinja2

        template_str = TEMPLATES.get(article_type, TEMPLATES[ArticleType.TECHNICAL])
        env = jinja2.Environment(undefined=jinja2.Undefined)
        template = env.from_string(template_str)

        all_sources = [s for item in knowledge_items for s in item.sources]
        all_tag_names = list(
            {t.name for item in knowledge_items for t in item.tags}
        )
        intro = additional_context or (
            knowledge_items[0].summary or knowledge_items[0].content[:200]
            if knowledge_items
            else ""
        )

        return template.render(
            title=title,
            outline=outline,
            knowledge_items=knowledge_items,
            sources=all_sources,
            tags=", ".join(all_tag_names),
            intro_content=intro,
            now=datetime.now(UTC).strftime("%Y-%m-%d"),
        )
