// The API's and the MCP server's addresses the app prints in screenshots (the setup checklist's CI snippet and prompt,
// the account page's `claude mcp add`, cigen.yml): production's, as the server's meta tags give them there
// (frontend/src/lib/hosts.ts), not the test server's. The site and the app get no tag, so links and requests stay on
// the test server: the app fetches by path, and these two addresses are only shown. The webhook addresses the server
// builds name production's API too: visual.sh sets VISUALCI_API_URL on `serve`.

/** Production's API and MCP hosts. */
const PUBLIC_HOSTS = { api: 'https://api.visualci.com', mcp: 'https://mcp.visualci.com' }

/** Give every page `ctx` opens the API's and the MCP server's host tags, first in the document so they're the ones
 * found, before the page's own scripts run. */
export async function showPublicHosts(ctx) {
  await ctx.addInitScript((hosts) => {
    const add = () => {
      for (const [name, url] of Object.entries(hosts)) {
        const meta = document.createElement('meta')
        meta.name = `visualci-${name}-url`
        meta.content = url
        document.documentElement.prepend(meta)
      }
    }
    // The page's <html> can still be to come when this runs
    if (document.documentElement) add()
    else new MutationObserver((_, seen) => document.documentElement && (seen.disconnect(), add())).observe(document, { childList: true })
  }, PUBLIC_HOSTS)
}
