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
  }
  const navigated: string[] = []
  const self = {
    addEventListener: (name: string, fn: Handler) => (handlers[name] = fn),
    skipWaiting: vi.fn(),
    clients: {
      claim: vi.fn(async () => {}),
      get: async () => ({ navigate: async (url: string) => void navigated.push(url) }),
    },
    registration: { unregister: vi.fn(async () => true) },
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
  async function visit(path: string, mode = 'navigate') {
    let answered: Promise<Response> | undefined
    const waits: Promise<unknown>[] = []
    handlers.fetch({
      request: { url: `https://app.visualci.test${path}`, mode, method: 'GET' },
      resultingClientId: 'page',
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
    w.serve(async () => answer('<html>shell</html>', { shell: true }))
    expect(w.fetched).toHaveLength(3)
    await w.visit('/old-slug/web')
    w.serve(() => new Promise(() => {}))
    // Never from the copy again: this navigation waits for the network
    const pending = w.visit('/old-slug/web')
    const raced = await Promise.race([pending.then(() => 'answered'), new Promise((done) => setTimeout(() => done('waiting'), 100))])
    expect(raced).toBe('waiting')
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
    const waits: Promise<unknown>[] = []
    w.handlers.activate({ waitUntil: (p: Promise<unknown>) => void waits.push(p) })
    await Promise.all(waits)
    expect(w.self.registration.unregister).toHaveBeenCalled()
    expect((await w.visit('/acme')).response).toBeUndefined()
  })
})

// index.html's guard against a kept shell whose assets a later deploy removed

function page() {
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
    caches: { delete: async (name: string) => void deleted.push(name) },
    location: { reload: vi.fn() },
  }
  const script = index.match(/<script>\s*(\/\/ A shell the service worker kept[\s\S]*?)<\/script>/)![1]
  new Function('addEventListener', 'sessionStorage', 'caches', 'location', 'window', script)(
    win.addEventListener,
    win.sessionStorage,
    win.caches,
    win.location,
    win,
  )
  const fire = async (name: string, target?: object) => {
    for (const fn of listeners[name] ?? []) fn({ target })
    await new Promise((done) => setTimeout(done, 0))
  }
  return { win, session, deleted, fire }
}

describe("index.html's stale shell guard", () => {
  it('drops the kept shell and reloads once when an asset is gone, never in a loop', async () => {
    const first = page()
    await first.fire('error', { src: 'https://app.visualci.test/assets/main-OLD.js' })
    expect(first.deleted).toEqual(['vci-shell-v1'])
    expect(first.win.location.reload).toHaveBeenCalledTimes(1)
    await first.fire('load')
    expect(first.session.get('vci-stale-shell')).toBe('1')

    // The reloaded page misses an asset again: no second reload
    const again = page()
    again.session.set('vci-stale-shell', '1')
    await again.fire('error', { href: 'https://app.visualci.test/assets/main-OLD.css' })
    expect(again.win.location.reload).not.toHaveBeenCalled()
  })

  it('clears its flag a while after a load with every asset, and ignores other files', async () => {
    vi.useFakeTimers()
    const p = page()
    p.session.set('vci-stale-shell', '1')
    p.fire('error', { src: 'https://pa.docspring.com/js/script.js' })
    p.fire('load')
    expect(p.session.has('vci-stale-shell')).toBe(true)
    vi.advanceTimersByTime(5_000)
    expect(p.win.location.reload).not.toHaveBeenCalled()
    expect(p.session.has('vci-stale-shell')).toBe(false)
  })

  it("keeps its flag when a preloaded module's error comes after the load event", async () => {
    vi.useFakeTimers()
    const p = page()
    p.session.set('vci-stale-shell', '1')
    p.fire('load')
    p.fire('error', { href: 'https://app.visualci.test/assets/shared-OLD.js' })
    vi.advanceTimersByTime(5_000)
    expect(p.win.location.reload).not.toHaveBeenCalled()
    expect(p.session.get('vci-stale-shell')).toBe('1')
  })

  it('names the cache the worker keeps', () => {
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
