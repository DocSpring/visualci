// VisualCI's hosts: the site (landing page and docs), the app, the API and the MCP server. Where they're separate (as
// on visualci.com), every page carries them as meta tags: the server writes them into the app's page
// (app/src/http/app_shell.rs) and the build into the site's (scripts/hosts.mjs). With no tags (a dev server, a
// self-hosted install on one host) one origin serves everything. Server rendering (the prerendered site, which has no
// document) uses the hosts it was built for.
type Name = 'site' | 'app' | 'api' | 'mcp'

function configured(name: Name): string | null {
  if (typeof document === 'undefined') {
    return typeof __VISUALCI_HOSTS__ === 'undefined' ? null : __VISUALCI_HOSTS__[name]
  }
  return document.querySelector(`meta[name="visualci-${name}-url"]`)?.getAttribute('content') || null
}

function base(name: Name): string {
  const url = configured(name)
  if (url) return url.replace(/\/+$/, '')
  return typeof window === 'undefined' ? '' : window.location.origin
}

export const siteUrl = (path = '/') => `${base('site')}${path}`
export const appUrl = (path = '/') => `${base('app')}${path}`
export const apiUrl = () => base('api')
export const mcpUrl = () => `${base('mcp')}/mcp`

/** Whether this page is the app on a host of its own, where the landing page never shows. */
export const onAppHost = () => {
  const app = configured('app')
  if (!app || typeof window === 'undefined') return false
  try {
    return new URL(app).host === window.location.host
  } catch {
    return false
  }
}

/** Leave for another page, replacing this one in the history (a function of its own so tests can see it). */
export const leaveFor = (url: string) => window.location.replace(url)
