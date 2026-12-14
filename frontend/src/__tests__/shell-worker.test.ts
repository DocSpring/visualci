import { afterEach, describe, expect, it, vi } from 'vitest'
import worker from '../../public/sw.js?raw'
import index from '../../index.html?raw'
import { shellWorkerWanted } from '../lib/shellWorker'

// public/sw.js, run against a stand-in for the browser: its own `self`, Cache Storage and fetch.

type Handler = (event: unknown) => void

/** A response as fetch gives it: `basic` (same origin) or `opaqueredirect` (a navigation the server redirected). */
function answer(body: string, init: { shell?: boolean; type?: string; status?: number } = {}): Response {
  const make = (): Response => {
    const headers = new Headers({ 'content-type': 'text/html' })
    if (init.shell) headers.set('x-visualci-shell', '1')
    const r = new Response(body, { status: init.status ?? 200, headers })
    Object.defineProperty(r, 'type', { value: init.type ?? 'basic' })
    r.clone = make
    return r
  }
  return make()
}

function boot(source = worker) {
  const handlers: Record<string, Handler> = {}
  const stores = new Map<string, Map<string, Response>>()
  const cacheOf = (name: string) => {
    if (!stores.has(name)) stores.set(name, new Map())
    const store = stores.get(name)!
    return {
      match: async (key: string) => store.get(key)?.clone(),
      put: async (key: string, value: Response) => void store.set(key, value),
    }
  }
  const caches = {
    open: async (name: string) => cacheOf(name),
    delete: async (name: string) => stores.delete(name),
    keys: async () => [...stores.keys()],
  }
  const navigated: string[] = []
  // The page a navigation opens: there at once, unless a test says it opens late
  let pageOpens = 0
  const self = {
    addEventListener: (name: string, fn: Handler) => (handlers[name] = fn),
    skipWaiting: vi.fn(),
    clients: {
      claim: vi.fn(async () => {}),
      get: async () => (pageOpens-- > 0 ? undefined : { navigate: async (url: string) => void navigated.push(url) }),
    },
    registration: { unregister: vi.fn(async () => true), navigationPreload: { enable: vi.fn(async () => {}) } },
  }
  let server: (url: string) => Promise<Response> = async () => answer('<html>shell</html>', { shell: true })
  const fetched: string[] = []
  // The network takes a moment, as it does: the worker's own copy is quicker
  const fetch = (request: { url: string }) => {
    fetched.push(request.url)
    return new Promise((done) => setTimeout(done, 20)).then(() => server(request.url))
  }
  new Function('self', 'caches', 'fetch', source)(self, caches, fetch)

  /** A navigation (or another request): what the page gets, and whether the worker answered at all. */
  async function visit(path: string, mode = 'navigate', preloadResponse?: Promise<Response>) {
    let answered: Promise<Response> | undefined
    const waits: Promise<unknown>[] = []
    handlers.fetch({
      request: { url: `https://app.visualci.test${path}`, mode, method: 'GET' },
      resultingClientId: 'page',
      preloadResponse,
      respondWith: (r: Promise<Response>) => (answered = r),
      waitUntil: (p: Promise<unknown>) => void waits.push(p),
    })
    const response = answered && (await answered)
    // Let the worker finish its own work (the fresh copy, learning, a reload), unless the network never answers
    await Promise.race([Promise.all(waits), new Promise((done) => setTimeout(done, 150))])
    return { response, body: response && (await response.text()) }
  }
  return {
    visit,
    self,
    handlers,
    stores,
    fetched,
    navigated,
    serve: (fn: typeof server) => (server = fn),
    openLate: () => (pageOpens = 1),
    activate: async () => {
      const waits: Promise<unknown>[] = []
      handlers.activate({ waitUntil: (p: Promise<unknown>) => void waits.push(p) })
      await Promise.all(waits)
    },
  }
}

afterEach(() => vi.useRealTimers())

describe('the shell service worker', () => {
  it("answers an app page from the network first, then from its copy, still fetching it fresh", async () => {
    const w = boot()
    expect((await w.visit('/visualcihq/cal-diy/builds/7')).body).toBe('<html>shell</html>')
    w.serve(() => new Promise(() => {})) // the network never answers: the copy must not wait for it
    const second = w.visit('/visualcihq/cal-diy/builds/8')
    const { body } = await Promise.race([second, new Promise<never>((_, no) => setTimeout(() => no(new Error('waited')), 200))])
    expect(body).toBe('<html>shell</html>')
    expect(w.fetched).toHaveLength(2)
  })

  it('keeps the newest shell the server sent', async () => {
    const w = boot()
    await w.visit('/acme')
    w.serve(async () => answer('<html>new shell</html>', { shell: true }))
    expect((await w.visit('/acme/web')).body).toBe('<html>shell</html>')
    expect((await w.visit('/acme/web')).body).toBe('<html>new shell</html>')
  })

  it('loads the page again when the server sends a newer shell than the copy it answered with', async () => {
    const w = boot()
    w.serve(async () => answer('<html><script src="/assets/main-A1.js"></script></html>', { shell: true }))
    await w.visit('/acme')
    // A release since the last visit: the old copy shows at once, then the page loads the new release
    w.serve(async () => answer('<html><script src="/assets/main-B2.js"></script></html>', { shell: true }))
    expect((await w.visit('/acme/web')).body).toContain('main-A1.js')
    expect(w.navigated).toEqual(['https://app.visualci.test/acme/web'])
  })

  it("doesn't load the page again for a shell that differs only per request (a nonce): the same build", async () => {
    const w = boot()
    let nonce = 0
    w.serve(async () => answer(`<html><script nonce="n${nonce++}" src="/assets/main-A1.js"></script></html>`, { shell: true }))
    await w.visit('/acme')
    await w.visit('/acme/web')
    await w.visit('/acme/builds')
    expect(w.navigated).toEqual([])
  })

  it("doesn't load the page again when the copy was current", async () => {
    const w = boot()
    await w.visit('/acme')
    expect((await w.visit('/acme/web')).body).toBe('<html>shell</html>')
    expect((await w.visit('/acme/builds')).body).toBe('<html>shell</html>')
    expect(w.navigated).toEqual([])
  })

  it("never answers a server page, the root or a path it hasn't seen, from its copy", async () => {
    const w = boot()
    await w.visit('/acme')
    w.serve(async (url) => answer(`<html>server ${new URL(url).pathname}</html>`))
    expect((await w.visit('/oauth/authorize')).body).toBe('<html>server /oauth/authorize</html>')
    expect((await w.visit('/oauth/authorize')).body).toBe('<html>server /oauth/authorize</html>')
    expect((await w.visit('/')).body).toBe('<html>server /</html>')
    expect((await w.visit('/other-org')).body).toBe('<html>server /other-org</html>')
  })

  it("loads the page from the server when it answers a kept path differently now (an organization's old slug)", async () => {
    const w = boot()
    await w.visit('/old-slug/web')
    w.serve(async () => answer('', { type: 'opaqueredirect', status: 302 }))
    // This once, the copy shows; the server's redirect then takes over, and the segment isn't the app's any more
    expect((await w.visit('/old-slug/web')).body).toBe('<html>shell</html>')
    expect(w.navigated).toEqual(['https://app.visualci.test/old-slug/web'])
    expect((await w.visit('/old-slug/web')).response?.type).toBe('opaqueredirect')
    expect(w.fetched).toHaveLength(3)
    expect(w.navigated).toHaveLength(1)
  })

  it('finds the page to reload when it opens a moment after the answer', async () => {
    const w = boot()
    await w.visit('/acme/web')
    w.serve(async () => answer('<html>a server page</html>'))
    w.openLate()
    await w.visit('/acme/web')
    await new Promise((done) => setTimeout(done, 600))
    expect(w.navigated).toEqual(['https://app.visualci.test/acme/web'])
  })

  it('takes an error or a failed fetch as no answer: the copy stays, and nothing reloads', async () => {
    const w = boot()
    await w.visit('/visualcihq/cal-diy')
    for (const failing of [
      async () => answer('<html>502 Bad Gateway</html>', { status: 502 }),
      async () => answer('<html>Too many requests</html>', { status: 429 }),
      async () => answer('', { status: 404 }), // a file-like path under the organization (/visualcihq/logo.png)
      async () => Promise.reject(new TypeError('Failed to fetch')),
    ]) {
      w.serve(failing)
      expect((await w.visit('/visualcihq/cal-diy/builds/7')).body).toBe('<html>shell</html>')
    }
    expect(w.navigated).toEqual([])
    w.serve(() => new Promise(() => {}))
    expect((await w.visit('/visualcihq/cal-diy/builds/8')).body).toBe('<html>shell</html>')
  })

  it('answers a segment again once the server sends the shell for it again', async () => {
    const w = boot()
    await w.visit('/acme')
    w.serve(async () => answer('', { type: 'opaqueredirect', status: 302 }))
    await w.visit('/acme')
    w.serve(async () => answer('<html>shell again</html>', { shell: true }))
    expect((await w.visit('/acme')).body).toBe('<html>shell again</html>')
    w.serve(() => new Promise(() => {}))
    expect((await w.visit('/acme/web')).body).toBe('<html>shell again</html>')
  })

  it("never learns the server's own segments, even when one answers with the shell (an odd URL)", async () => {
    const w = boot()
    for (const path of ['/auth/x/y', '/login/', '/github/foo', '/oauth/z', '/api/ui/zzz']) await w.visit(path)
    w.serve(async () => answer('<html>sign-in callback</html>'))
    expect((await w.visit('/auth/github/callback?code=once')).body).toBe('<html>sign-in callback</html>')
    expect(w.fetched.filter((u) => u.includes('code=once'))).toHaveLength(1)
  })

  it("uses the browser's navigation preload when there is one", async () => {
    const w = boot()
    await w.activate()
    expect(w.self.registration.navigationPreload.enable).toHaveBeenCalled()
    const { body } = await w.visit('/oauth/authorize', 'navigate', Promise.resolve(answer('<html>preloaded</html>')))
    expect(body).toBe('<html>preloaded</html>')
    expect(w.fetched).toEqual([])
  })

  it('drops copies an earlier worker kept under another name', async () => {
    const w = boot()
    w.stores.set('vci-shell-v0', new Map())
    w.stores.set('someone-else', new Map())
    await w.visit('/acme')
    await w.activate()
    expect([...w.stores.keys()].sort()).toEqual(['someone-else', 'vci-shell-v1'])
  })

  it('leaves API reads, assets and streams alone', async () => {
    const w = boot()
    await w.visit('/acme')
    for (const mode of ['cors', 'same-origin', 'no-cors']) {
      expect((await w.visit('/api/ui/me', mode)).response).toBeUndefined()
    }
  })

  it('with its kill switch off, drops its copy and unregisters, answering nothing', async () => {
    const w = boot(worker.replace('const ENABLED = true', 'const ENABLED = false'))
    w.stores.set('vci-shell-v1', new Map())
    await w.activate()
    expect(w.self.registration.unregister).toHaveBeenCalled()
    expect(w.stores.size).toBe(0)
    expect((await w.visit('/acme')).response).toBeUndefined()
  })
})

// index.html's guard against a kept shell whose main script a later deploy removed

function page(controlled = true) {
  const listeners: Record<string, ((ev: unknown) => void)[]> = {}
  const session = new Map<string, string>()
  const deleted: string[] = []
  const win = {
    addEventListener: (name: string, fn: (ev: unknown) => void) => void (listeners[name] ??= []).push(fn),
    sessionStorage: {
      getItem: (k: string) => session.get(k) ?? null,
      setItem: (k: string, v: string) => void session.set(k, v),
      removeItem: (k: string) => void session.delete(k),
    },
    caches: {
      keys: async () => ['vci-shell-v1', 'vci-shell-v0', 'someone-else'],
      delete: async (name: string) => void deleted.push(name),
    },
    navigator: { serviceWorker: controlled ? { controller: {} } : { controller: null } },
    location: { reload: vi.fn() },
  }
  const script = index.match(/<script>\s*(\/\/ A shell the service worker kept[\s\S]*?)<\/script>/)![1]
  new Function('addEventListener', 'sessionStorage', 'caches', 'navigator', 'location', script)(
    win.addEventListener,
    win.sessionStorage,
    win.caches,
    win.navigator,
    win.location,
  )
  const fire = async (name: string, target?: object) => {
    for (const fn of listeners[name] ?? []) fn({ target })
    await new Promise((done) => setTimeout(done, 0))
  }
  return { win, session, deleted, fire }
}

const mainScript = { tagName: 'SCRIPT', type: 'module', src: 'https://app.visualci.test/assets/main-OLD.js' }

describe("index.html's stale shell guard", () => {
  it("drops the kept shell and reloads once when the main script is gone, never in a loop", async () => {
    const first = page()
    await first.fire('error', mainScript)
    expect(first.deleted).toEqual(['vci-shell-v1', 'vci-shell-v0'])
    expect(first.win.location.reload).toHaveBeenCalledTimes(1)
    await first.fire('load')
    expect(first.session.get('vci-stale-shell')).toBe('1')

    // The reloaded page misses it again: no second reload
    const again = page()
    again.session.set('vci-stale-shell', '1')
    await again.fire('error', mainScript)
    expect(again.win.location.reload).not.toHaveBeenCalled()
  })

  it('ignores other failures: an image, a stylesheet, a preload, a third-party script, anything after the load', async () => {
    const p = page()
    await p.fire('error', { tagName: 'IMG', src: 'https://app.visualci.test/assets/logo-OLD.png' })
    await p.fire('error', { tagName: 'LINK', href: 'https://app.visualci.test/assets/main-OLD.css' })
    await p.fire('error', { tagName: 'LINK', href: 'https://app.visualci.test/assets/shared-OLD.js' })
    await p.fire('error', { tagName: 'SCRIPT', type: '', src: 'https://pa.docspring.com/js/script.js' })
    await p.fire('load')
    await p.fire('error', mainScript)
    expect(p.win.location.reload).not.toHaveBeenCalled()
    expect(p.deleted).toEqual([])
  })

  it("leaves a page the worker didn't answer alone", async () => {
    const p = page(false)
    await p.fire('error', mainScript)
    expect(p.win.location.reload).not.toHaveBeenCalled()
  })

  it('clears its flag once a page has loaded its script', async () => {
    const p = page()
    p.session.set('vci-stale-shell', '1')
    await p.fire('load')
    expect(p.session.has('vci-stale-shell')).toBe(false)
  })

  it('names the caches the worker keeps', () => {
    expect(worker).toContain("const CACHE = 'vci-shell-v1'")
  })
})

describe('registering the worker', () => {
  const storage = (v: string | null) => ({ getItem: () => v })
  it('is for production browsers that have service workers, not automation unless a test asks', () => {
    const browser = { serviceWorker: {}, webdriver: false } as unknown as Navigator
    const driven = { serviceWorker: {}, webdriver: true } as unknown as Navigator
    expect(shellWorkerWanted(browser, storage(null), true)).toBe(true)
    expect(shellWorkerWanted(browser, storage(null), false)).toBe(false)
    expect(shellWorkerWanted(driven, storage(null), true)).toBe(false)
    expect(shellWorkerWanted(driven, storage('on'), true)).toBe(true)
    expect(shellWorkerWanted({} as Navigator, storage('on'), true)).toBe(false)
  })
})
