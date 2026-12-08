# Chieko + GitHub Copilot Examples

This directory shows how to use GitHub Copilot with Chieko's MCP servers.

## Prerequisites

1. Configure Chieko MCP servers in VS Code:

```json
// .vscode/settings.json
{
  "github.copilot.chat.mcp.servers": {
    "chieko-knowledge": {
      "command": "uv",
      "args": ["--directory", "${workspaceFolder}", "run", "chieko-knowledge-server"],
      "env": {
        "CHIEKO_VAULT_PATH": "${env:HOME}/.chieko/vault"
      }
    },
    "chieko-research": {
      "command": "uv",
      "args": ["--directory", "${workspaceFolder}", "run", "chieko-research-server"]
    },
    "chieko-web-search": {
      "command": "uv",
      "args": ["--directory", "${workspaceFolder}", "run", "chieko-web-search-server"]
    }
  }
}
```

2. Open GitHub Copilot Chat in VS Code (`Ctrl+Shift+I`)

## Example Prompts

### Knowledge Management

```
@chieko-knowledge Add a knowledge item titled "FastAPI Best Practices" about
async endpoint design, dependency injection, and Pydantic validation.
Tag it with: python, fastapi, web.
```

```
@chieko-knowledge Search my vault for everything about "Model Context Protocol"
```

```
@chieko-knowledge List my recent knowledge items
```

### Research Workflows

```
@chieko-research Create a new research session titled "MCP Ecosystem Analysis 2025"
with description "Surveying the growing MCP server ecosystem"
```

```
@chieko-research Fetch and save this URL to my current research session:
https://modelcontextprotocol.io/introduction
```

```
@chieko-research Generate a research report for session <session-id>
```

### Combined Workflows

```
I want to research "vector databases for AI applications".
1. Create a research session
2. Search my vault for existing knowledge on the topic
3. Fetch the Pinecone docs at https://docs.pinecone.io
4. Add a note summarizing what I know so far
5. Generate a preliminary research report
```
