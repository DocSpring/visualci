/** The local build (`vite build --mode review`): `visualci review`'s screens, which the CLI serves on 127.0.0.1 for one
 * build of the repository it runs in (Local VisualCI, sc-12046), and `visualci report`'s page (`--mode report`), the
 * same screens read-only in one file. Hosted-only controls hide when it's true. */
export const LOCAL = import.meta.env.MODE === 'review' || import.meta.env.MODE === 'report'

/** `visualci report`'s page: no server, no token, every answer in the page (lib/report.ts). */
export const REPORT = import.meta.env.MODE === 'report'

const KEY = 'vci-review-token'

function stored(): string | null {
  try {
    return sessionStorage.getItem(KEY)
  } catch {
    return null
  }
}

let memory: string | null = null

async function works(token: string): Promise<boolean> {
  try {
    const r = await fetch('/api/local/info', { headers: { Authorization: `Bearer ${token}` } })
    return r.ok
  } catch {
    return false
  }
}

/**
 * Takes the token from the link `visualci review` printed (`/#t=<token>`) and drops it from the address. The fragment
 * never reaches a server, and the token lives in this tab's sessionStorage: nothing goes to disk, nothing reaches
 * another server on 127.0.0.1 (unlike a cookie), and the link carries it to each new tab. A token from the address
 * replaces one that works only when the server takes it, so another site opening `127.0.0.1:<port>/#t=junk` can't
 * sign the tab out.
 */
export async function adoptLinkToken(): Promise<void> {
  if (REPORT) return
  memory = stored()
  const match = /^#t=([0-9a-f]{64})$/.exec(window.location.hash)
  if (window.location.hash) history.replaceState(null, '', window.location.href.split('#')[0])
  if (!match || match[1] === memory) return
  if (memory && !(await works(match[1]))) return
  memory = match[1]
  try {
    sessionStorage.setItem(KEY, memory)
  } catch {
    // Storage off: the token lasts as long as this page
  }
}

/** The token every API request sends as `Authorization: Bearer` (review_guard.rs). */
export function localToken(): string | null {
  return memory
}
