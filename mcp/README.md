# The official MCP Registry entry

`server.json` lists VisualCI's MCP server in the official MCP Registry (registry.modelcontextprotocol.io) as
`com.visualci/mcp`. Glama, PulseMCP and GitHub's MCP registry copy their listings from it.

The registry checks that we own visualci.com with an Ed25519 key. Its public half is a TXT record on the zone
(`v=MCPv1; k=ed25519; p=...`, in talira-ai/infra `terraform/cloudflare-products/visualci.tf`). The private half, a hex
seed, is the 1Password item `nathans-ai-agents/visualci-mcp-registry-key`. A new key means a new TXT record first.

Sign-in is OAuth: the server's 401 carries `WWW-Authenticate` with its protected-resource metadata, and it supports
dynamic client registration and client ID metadata documents. Personal and project tokens are listed as an optional
`Authorization` header, for CI and scripts.

`version` is the entry's own version: the registry refuses to publish the same version twice, so raise the patch number
for every change to this file. To publish:

```sh
mcp-publisher validate mcp/server.json
mcp-publisher login dns --domain visualci.com --private-key "$(op read op://nathans-ai-agents/visualci-mcp-registry-key/credential)"
mcp-publisher publish mcp/server.json
```

`mcp-publisher` comes from the releases of github.com/modelcontextprotocol/registry.
