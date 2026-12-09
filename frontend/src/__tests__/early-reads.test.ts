import html from '../../index.html?raw'
import { describe, expect, it, vi } from 'vitest'
import { early, request } from '../api/client'

/** index.html's early-reads script, run for `path`: the reads it starts. */
function readsFor(path: string): string[] {
  const script = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]).find((s) => s.includes('__vciEarly'))
  if (!script) throw new Error('no early-reads script in index.html')
  const win: { __vciEarly?: { reads: Record<string, unknown> } } = {}
  const started: string[] = []
  new Function('window', 'location', 'fetch', script)(win, { pathname: path }, (p: string) => {
    started.push(p)
    return Promise.resolve(new Response('{}'))
  })
  expect(Object.keys(win.__vciEarly?.reads ?? {})).toEqual(started)
  return started
}

describe("index.html's early reads", () => {
  it('start who is signed in and the page in the address, beside the app script', () => {
    expect(readsFor('/')).toEqual(['/api/ui/me'])
    expect(readsFor('/acme')).toEqual(['/api/ui/me', '/api/ui/orgs/acme'])
    expect(readsFor('/acme/settings')).toEqual(['/api/ui/me', '/api/ui/orgs/acme'])
    expect(readsFor('/acme/web')).toEqual(['/api/ui/me', '/api/ui/orgs/acme/projects/web'])
    expect(readsFor('/acme/web/builds/7')).toEqual([
      '/api/ui/me',
      '/api/ui/orgs/acme/projects/web',
      '/api/ui/orgs/acme/projects/web/builds/7',
    ])
    // A snapshot's or a pull's page doesn't read the project, and a number the app reads differently isn't read
    expect(readsFor('/acme/web/builds/7/snapshots/abc')).toEqual(['/api/ui/me'])
    expect(readsFor('/acme/web/pulls/3')).toEqual(['/api/ui/me'])
    expect(readsFor('/acme/web/builds/007')).toEqual(['/api/ui/me'])
    expect(readsFor('/acme/web/nothing')).toEqual(['/api/ui/me'])
  })

  it("leave the app's own pages to the app", () => {
    for (const path of ['/account', '/staff/feedback', '/device', '/oauth/authorize']) {
      expect(readsFor(path)).toEqual(['/api/ui/me'])
    }
  })
})

describe('early()', () => {
  const holder = (at: number) => ({
    __vciEarly: { at, reads: { '/api/ui/me': Promise.resolve(new Response('{"user":1}')) } as Record<string, Promise<Response | null>> },
  })

  it('hands each early read over once', async () => {
    const h = holder(Date.now())
    const first = early('/api/ui/me', h)
    expect(first).not.toBeNull()
    expect(await (await first!)?.json()).toEqual({ user: 1 })
    expect(early('/api/ui/me', h)).toBeNull()
    expect(early('/api/ui/orgs/acme', h)).toBeNull()
  })

  it('reads again once the page has been open a while', () => {
    expect(early('/api/ui/me', holder(Date.now() - 60_000))).toBeNull()
    expect(early('/api/ui/me', {})).toBeNull()
  })
})

describe('request()', () => {
  it('reads again itself when the early read failed', async () => {
    const w = window as unknown as { __vciEarly?: unknown }
    w.__vciEarly = { at: Date.now(), reads: { '/api/ui/me': Promise.resolve(null) } }
    const fetched = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('{"user":2}'))
    try {
      expect(await request('GET', '/api/ui/me')).toEqual({ user: 2 })
      expect(fetched).toHaveBeenCalledOnce()
    } finally {
      fetched.mockRestore()
      delete w.__vciEarly
    }
  })
})
