// VisualCI's four hosts (the site, the app, the API and the MCP server), as the pages find them. The app's page gets
// them from the server, which writes them into index.html as meta tags (app/src/http/app_shell.rs); the site's
// prerendered pages get the same tags at build time, from VISUALCI_SITE_URL, VISUALCI_APP_URL, VISUALCI_API_URL and
// VISUALCI_MCP_URL (all four, or none for visualci.com's). src/lib/hosts.ts reads them.

export const NAMES = ['site', 'app', 'api', 'mcp']

const PRODUCTION = {
  site: 'https://visualci.com',
  app: 'https://app.visualci.com',
  api: 'https://api.visualci.com',
  mcp: 'https://mcp.visualci.com',
}

/** The hosts the prerendered site links to. */
export function buildHosts(env) {
  const set = NAMES.filter((n) => env[`VISUALCI_${n.toUpperCase()}_URL`])
  if (set.length === 0) return PRODUCTION
  if (set.length < NAMES.length) {
    throw new Error(`set all four of VISUALCI_SITE_URL, _APP_URL, _API_URL and _MCP_URL, or none (set: ${set.join(', ')})`)
  }
  return Object.fromEntries(NAMES.map((n) => [n, env[`VISUALCI_${n.toUpperCase()}_URL`].trim().replace(/\/+$/, '')]))
}

const attribute = (value) => value.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/** The meta tags, one per host, as app_shell writes them too. */
export function hostsMeta(hosts) {
  return NAMES.map((n) => `<meta name="visualci-${n}-url" content="${attribute(hosts[n])}" />`).join('')
}
