export type Hosts = { site: string; app: string; api: string; mcp: string }
export const NAMES: readonly ['site', 'app', 'api', 'mcp']
/** The hosts the prerendered site links to: VISUALCI_*_URL (all four), else visualci.com's. */
export function buildHosts(env: Record<string, string | undefined>): Hosts
/** The meta tags, one per host, as app_shell writes them too. */
export function hostsMeta(hosts: Hosts): string
