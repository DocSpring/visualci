# The official MCP Registry entry

`server.json` lists VisualCI's MCP server in the official MCP Registry (registry.modelcontextprotocol.io) as
`com.visualci/mcp`. Glama, PulseMCP and GitHub's MCP registry copy their listings from it.

The registry checks that we own visualci.com with an Ed25519 key. Its public half is a TXT record on the zone
(`v=MCPv1; k=ed25519; p=...`, in talira-ai/infra `terraform/cloudflare-products/visualci.tf`). The private half, a hex
seed, is the 1Password item `nathans-ai-agents/visualci-mcp-registry-key`. A new key means a new TXT record first.

To publish a new version, raise `version` (to the workspace version in `Cargo.toml`), then run:

```sh
mcp-publisher validate mcp/server.json
mcp-publisher login dns --domain visualci.com --private-key "$(op read op://nathans-ai-agents/visualci-mcp-registry-key/credential)"
mcp-publisher publish mcp/server.json
```

`mcp-publisher` comes from the releases of github.com/modelcontextprotocol/registry.
