// A page from an earlier build, after a deploy. The shell's service worker (public/sw.js) answers a navigation with
// the copy it holds and fetches the new one meanwhile, so the first page someone opens after a deploy runs the build
// before it. That build doesn't know the routes or reads the deploy added: on 14 Dec 2026 a new page (/account/cigen)
// matched the old build's project route and said "Not found" until a reload. A lazy chunk can fail the same way.
//
// When the page finds nothing (a 404, a route with no match) or a chunk fails to load, it asks the server for its
// shell. If that names another build's script, the page reloads once to the same address. A note in the session
// (the build it reloaded for) stops a second reload, so a server that answers a stale shell can't make it loop.

/** The app's entry script in a page's HTML (`/assets/main-<hash>.js`): which build the page is. */
const ENTRY = /\/assets\/main-[\w-]+\.js/

/** The build a page's HTML names, or null (a dev server's page names no hashed script). */
export function buildOf(html: string): string | null {
  return ENTRY.exec(html)?.[0] ?? null
}

/** The session's note of the build a reload was for. */
const RELOADED_FOR = 'vci-reloaded-for-build'

interface Page {
  /** The page's own build: its entry script's address. */
  build: string | null
  href: string
  reload: () => void
  storage: Pick<Storage, 'getItem' | 'setItem'>
  fetch: typeof fetch
}

/** This page, in a browser. */
function thisPage(): Page {
  const script = document.querySelector<HTMLScriptElement>('script[type="module"][src*="/assets/main-"]')
  return {
    build: buildOf(script?.getAttribute('src') ?? ''),
    href: location.href,
    reload: () => location.reload(),
    storage: sessionStorage,
    fetch: (...args) => fetch(...args),
  }
}

/** Reload the page once when the server's shell is another build. Whether it reloads. Never throws: a failed check
 * leaves the page as it is. */
export async function reloadIfStale(page: Page = thisPage()): Promise<boolean> {
  if (!page.build) return false
  try {
    // Not a navigation, so the service worker doesn't answer it: the server's shell, as it is now
    const response = await page.fetch(page.href, { cache: 'no-store', credentials: 'same-origin', headers: { accept: 'text/html' } })
    if (!response.ok || response.headers.get('x-visualci-shell') !== '1') return false
    const current = buildOf(await response.text())
    if (!current || current === page.build) return false
    if (page.storage.getItem(RELOADED_FOR) === current) return false
    page.storage.setItem(RELOADED_FOR, current)
  } catch {
    return false
  }
  page.reload()
  return true
}
