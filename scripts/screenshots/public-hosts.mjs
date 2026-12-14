// The API's and the MCP server's addresses the app prints in screenshots (the setup checklist's CI snippet and prompt,
// the account page's `claude mcp add`, cigen.yml): production's, as the server's meta tags give them there
// (frontend/src/lib/hosts.ts), not the test server's. The site and the app get no tag, so links and requests stay on
// the test server: the app fetches by path, and these two addresses are only shown. The webhook addresses the server
// builds name production's API too: visual.sh sets VISUALCI_API_URL on `serve`.

/** Production's API and MCP hosts. */
const PUBLIC_HOSTS = { api: 'https://api.visualci.com', mcp: 'https://mcp.visualci.com' }

/** Give every page `target` (a context, or one page) opens host tags (`hosts`: production's API and MCP server by
 * default), first in the document so they're the ones found, before the page's own scripts run. A page's own tags
 * come after its context's, so they come first and win (a shot's `hosts`, such as a self-hosted install's). */
export async function showHosts(target, hosts = PUBLIC_HOSTS) {
  await target.addInitScript((hosts) => {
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
  }, hosts)
}
