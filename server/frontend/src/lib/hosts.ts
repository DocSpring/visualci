// VisualCI's hosts. On visualci.com the landing page and docs, the app, the API and the MCP server each have their own
// host; anywhere else (a dev server, a self-hosted install) one origin serves everything. The prerendered landing page
// and docs have no window, and are only served from visualci.com.
const DOMAIN = 'visualci.com'

function base(sub: '' | 'app' | 'api' | 'mcp'): string {
  const production = `https://${sub ? `${sub}.` : ''}${DOMAIN}`
  if (typeof window === 'undefined') return production
  const host = window.location.hostname
  return host === DOMAIN || host.endsWith(`.${DOMAIN}`) ? production : window.location.origin
}

/** On visualci.com itself, or prerendering for it: the site has no API to ask. */
export const onProductionSite = () => typeof window === 'undefined' || window.location.hostname === DOMAIN

export const siteUrl = (path = '/') => `${base('')}${path}`
export const appUrl = (path = '/') => `${base('app')}${path}`
export const apiUrl = () => base('api')
export const mcpUrl = () => `${base('mcp')}/mcp`
