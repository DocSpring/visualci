import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { visualci } from '../src/plugin.js'

type Handler = (...args: unknown[]) => unknown

/** The plugin registered on a stand-in for Cypress's `on`, with what it registered by event. */
function registered() {
  const events: Record<string, Handler | Record<string, Handler>> = {}
  const on = ((event: string, handler: Handler | Record<string, Handler>) => {
    events[event] = handler
  }) as unknown as Cypress.PluginEvents
  const config = { projectRoot: '/app' } as Cypress.PluginConfigOptions
  expect(visualci(on, config)).toBe(config)
  return events
}

describe('the plugin', () => {
  let dir: string
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), 'visualci-cypress-'))
    process.env.VISUALCI_SNAPSHOTS_DIR = join(dir, 'snaps')
  })
  afterEach(() => {
    delete process.env.VISUALCI_SNAPSHOTS_DIR
  })

  it('queues what Cypress saved under the browser and OS, from a fresh folder', () => {
    const events = registered()
    const shot = join(dir, 'signup form.png')
    writeFileSync(shot, 'png')
    ;(events['before:run'] as Handler)()
    const task = (events.task as Record<string, Handler>)['visualci:queue']
    expect(task({ name: 'signup/form', path: shot, threshold: 0.1, browser: 'chrome' })).toBeNull()
    const [entry] = readFileSync(join(dir, 'snaps', 'manifest.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map((l) => JSON.parse(l))
    expect(entry).toMatchObject({ name: 'signup/form', threshold: 0.1, platform: expect.stringMatching(/^chrome-/) })
    expect(readFileSync(entry.path, 'utf8')).toBe('png')
  })

  it('compares two captures, and records in the meta when they took more than two or never settled', () => {
    const tasks = registered().task as Record<string, Handler>
    const [a, b, c] = ['a.png', 'b.png', 'c.png'].map((f) => join(dir, f))
    writeFileSync(a, 'one')
    writeFileSync(b, 'one')
    writeFileSync(c, 'two')
    expect([tasks['visualci:same']([a, b]), tasks['visualci:same']([a, c])]).toEqual([true, false])
    tasks['visualci:queue']({ name: 'still', path: a, browser: 'chrome', captures: 2, settled: true })
    tasks['visualci:queue']({ name: 'loading', path: a, browser: 'chrome', captures: 3, settled: true })
    tasks['visualci:queue']({ name: 'ticking', path: c, browser: 'chrome', captures: 5, settled: false })
    const meta = readFileSync(join(dir, 'snaps', 'manifest.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map((l) => JSON.parse(l).meta)
    expect(meta).toEqual([undefined, { settled_after_captures: 3 }, { unsettled_after_captures: 5 }])
  })

  it('names a screenshot Cypress saved no file for', () => {
    const task = (registered().task as Record<string, Handler>)['visualci:queue']
    expect(() => task({ name: 'home', path: '', browser: 'chrome' })).toThrow('Cypress saved no file for home')
  })

  it('uploads when the run ends (and sends nothing without a token)', () => {
    const events = registered()
    expect(() => (events['after:run'] as Handler)()).not.toThrow()
  })
})
