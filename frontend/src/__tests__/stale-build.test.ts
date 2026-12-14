import { describe, expect, it, vi } from 'vitest'
import { buildOf, reloadIfStale } from '../lib/staleBuild'

// A page from an earlier build reloads once to the current one (lib/staleBuild.ts)

const OLD = '/assets/main-BeT4B3l_.js'
const NEW = '/assets/main-C8ZLTj_i.js'

/** The server's shell, naming `script`. */
const shell = (script: string, init: { shell?: boolean; status?: number } = {}) =>
  new Response(`<!doctype html><html><head><script type="module" crossorigin src="${script}"></script></head></html>`, {
    status: init.status ?? 200,
    headers: init.shell === false ? {} : { 'x-visualci-shell': '1' },
  })

/** A page of build `build`, with the server answering `answer`. */
function page(build: string | null, answer: () => Promise<Response>) {
  const kept = new Map<string, string>()
  const reload = vi.fn()
  const fetch = vi.fn(answer)
  return {
    page: {
      build,
      href: 'https://app.visualci.com/account/cigen',
      reload,
      fetch: fetch as unknown as typeof globalThis.fetch,
      storage: { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) },
    },
    reload,
    fetch,
  }
}

describe('a page from an earlier build', () => {
  it('reads the build from the entry script', () => {
    expect(buildOf(`<script type="module" src="${NEW}"></script>`)).toBe(NEW)
    expect(buildOf('<script type="module" src="/src/main.tsx"></script>')).toBeNull()
  })

  it('reloads to the same address when the server has another build', async () => {
    const p = page(OLD, async () => shell(NEW))
    expect(await reloadIfStale(p.page)).toBe(true)
    expect(p.reload).toHaveBeenCalledTimes(1)
    // The server's page as it is now, past the service worker and the HTTP cache
    expect(p.fetch).toHaveBeenCalledWith('https://app.visualci.com/account/cigen', expect.objectContaining({ cache: 'no-store' }))
  })

  it('reloads only once for a build, so a stale answer after the reload cannot loop', async () => {
    const p = page(OLD, async () => shell(NEW))
    await reloadIfStale(p.page)
    expect(await reloadIfStale(p.page)).toBe(false)
    expect(p.reload).toHaveBeenCalledTimes(1)
  })

  it('stays when the server has the same build', async () => {
    const p = page(NEW, async () => shell(NEW))
    expect(await reloadIfStale(p.page)).toBe(false)
    expect(p.reload).not.toHaveBeenCalled()
  })

  it('stays when the check fails or the answer is not the shell', async () => {
    for (const answer of [
      async () => shell(NEW, { status: 502 }),
      async () => shell(NEW, { shell: false }),
      async () => Promise.reject(new TypeError('offline')),
    ]) {
      const p = page(OLD, answer)
      expect(await reloadIfStale(p.page)).toBe(false)
      expect(p.reload).not.toHaveBeenCalled()
    }
  })

  it('does nothing on a dev server, whose page names no build', async () => {
    const p = page(null, async () => shell(NEW))
    expect(await reloadIfStale(p.page)).toBe(false)
    expect(p.fetch).not.toHaveBeenCalled()
  })
})
