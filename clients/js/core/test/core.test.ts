import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { fileName, platformFor, queue, queueError, queued, reset, upload } from '../src/index.js'

/** A run's environment in a fresh folder, with a stub CLI that records each call and answers `build create` with 7. */
function run(extra: Record<string, string> = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'visualci-core-'))
  const log = join(dir, 'calls.log')
  const cli = join(dir, 'visualci')
  writeFileSync(cli, `#!/bin/sh\necho "$*" >> "${log}"\n[ "$1 $2" = "build create" ] && echo 7\nexit 0\n`)
  chmodSync(cli, 0o755)
  const env = { VISUALCI_SNAPSHOTS_DIR: join(dir, 'snaps'), VISUALCI_CLI: cli, ...extra }
  const calls = () => (existsSync(log) ? readFileSync(log, 'utf8').trim().split('\n') : [])
  const manifest = () =>
    readFileSync(join(env.VISUALCI_SNAPSHOTS_DIR, 'manifest.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map((l) => JSON.parse(l))
  return { dir, env, calls, manifest }
}

const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47])

describe('platformFor', () => {
  it('names the browser or project and the OS', () => {
    expect(platformFor('chromium', 'linux')).toBe('chromium-linux')
    expect(platformFor('webkit', 'darwin')).toBe('webkit-mac')
    expect(platformFor('Mobile Safari', 'win32')).toBe('mobile-safari-windows')
  })
})

describe('fileName', () => {
  it('keeps slashes as folders and never leaves the run folder', () => {
    expect(fileName('signup/dark/1280', '.png')).toMatch(/^signup\/dark\/1280-[0-9a-f]{8}\.png$/)
    expect(fileName('../../etc/passwd', '.png')).toMatch(/^etc\/passwd-[0-9a-f]{8}\.png$/)
    expect(fileName('a:b?c', '.png')).toMatch(/^a_b_c-[0-9a-f]{8}\.png$/)
    expect(() => fileName('../..', '.png')).toThrow("isn't a snapshot name")
  })

  it('gives names that clean up the same, or differ only in case, their own files', () => {
    const names = ['a?b', 'a!b', 'Home', 'home'].map((n) => fileName(n, '.png').toLowerCase())
    expect(new Set(names).size).toBe(4)
  })
})

describe('queue', () => {
  it('writes the file and a manifest line the CLI reads', () => {
    const { env, manifest } = run()
    const path = queue({ name: 'signup/form', platform: 'chromium-linux', threshold: 0.1 }, png, env)
    expect(readFileSync(path)).toEqual(Buffer.from(png))
    expect(path).toBe(join(env.VISUALCI_SNAPSHOTS_DIR, 'files', 'chromium-linux', fileName('signup/form', '.png')))
    expect(manifest()).toEqual([{ name: 'signup/form', path, platform: 'chromium-linux', threshold: 0.1 }])
  })

  it('copies a file the test wrote, so the test may delete it', () => {
    const { dir, env } = run()
    const source = join(dir, 'shot.png')
    writeFileSync(source, png)
    const path = queue({ name: 'home' }, source, env)
    expect(path).toBe(join(env.VISUALCI_SNAPSHOTS_DIR, 'files', 'default', fileName('home', '.png')))
  })

  it('keeps a platform inside the run folder', () => {
    const { env } = run()
    const path = queue({ name: 'home', platform: '../../escape' }, png, env)
    expect(path.startsWith(join(env.VISUALCI_SNAPSHOTS_DIR, 'files', 'escape'))).toBe(true)
    expect(readFileSync(path)).toEqual(Buffer.from(png))
  })

  it('counts a retried snapshot once, and a failed one too', () => {
    const { env, manifest } = run()
    queue({ name: 'home', platform: 'p' }, png, env)
    queue({ name: 'home', platform: 'p' }, png, env)
    queue({ name: 'home', platform: 'q' }, png, env)
    queueError({ name: 'broken', platform: 'p' }, 'it threw', env)
    expect(queued(env)).toBe(3)
    expect(manifest().at(-1)).toEqual({ name: 'broken', platform: 'p', error: 'it threw', kind: 'image' })
  })

  it('starts empty after a reset', () => {
    const { env } = run()
    queue({ name: 'home' }, png, env)
    reset(env)
    expect(queued(env)).toBe(0)
  })
})

describe('upload', () => {
  const quiet = () => {}

  it('sends nothing without a token, and says where the snapshots are', () => {
    const { env, calls } = run()
    queue({ name: 'home' }, png, env)
    const lines: string[] = []
    expect(upload({ env, log: (l) => lines.push(l) })).toEqual({ count: 1, skipped: 'no token' })
    expect(calls()).toEqual([])
    expect(lines[0]).toContain('set VISUALCI_TOKEN')
  })

  it('sends nothing when nothing was queued', () => {
    const { env, calls } = run({ VISUALCI_TOKEN: 't' })
    expect(upload({ env, log: quiet })).toEqual({ count: 0, skipped: 'nothing queued' })
    expect(calls()).toEqual([])
  })

  it("uploads to CI's build and finalizes this shard", () => {
    const { env, calls } = run({ VISUALCI_TOKEN: 't', VISUALCI_BUILD_ID: '42' })
    queue({ name: 'home' }, png, env)
    expect(upload({ env, shard: 2, log: quiet })).toEqual({ build: '42', count: 1 })
    const manifest = join(env.VISUALCI_SNAPSHOTS_DIR, 'manifest.jsonl')
    expect(calls()).toEqual([`upload --manifest ${manifest} --build 42`, 'build finalize --build 42 --shard 2'])
  })

  it('creates a local build when CI made none', () => {
    const { env, calls } = run({ VISUALCI_TOKEN: 't' })
    queue({ name: 'home' }, png, env)
    expect(upload({ env, log: quiet }).build).toBe('7')
    expect(calls()[0]).toBe('build create --mode local --subset')
    expect(calls().at(-1)).toBe('build finalize --build 7')
  })

  it('takes the shard from VISUALCI_SHARD', () => {
    const { env, calls } = run({ VISUALCI_TOKEN: 't', VISUALCI_BUILD_ID: '42', VISUALCI_SHARD: '0' })
    queue({ name: 'home' }, png, env)
    upload({ env, log: quiet })
    expect(calls().at(-1)).toBe('build finalize --build 42 --shard 0')
  })

  it('warns, never throws, when the CLI fails', () => {
    // A stub that fails, not /bin/false: macOS has only /usr/bin/false
    const failing = join(mkdtempSync(join(tmpdir(), 'visualci-core-')), 'visualci')
    writeFileSync(failing, '#!/bin/sh\nexit 1\n')
    chmodSync(failing, 0o755)
    const { env } = run({ VISUALCI_TOKEN: 't', VISUALCI_BUILD_ID: '42', VISUALCI_CLI: failing })
    queue({ name: 'home' }, png, env)
    expect(upload({ env, log: quiet })).toMatchObject({
      count: 1,
      skipped: 'failed',
      error: expect.stringContaining('exit 1'),
    })
  })

  it('warns, never throws, when the CLI is missing', () => {
    const { env } = run({ VISUALCI_TOKEN: 't', VISUALCI_BUILD_ID: '42', VISUALCI_CLI: '/nonexistent/visualci' })
    queue({ name: 'home' }, png, env)
    const lines: string[] = []
    const result = upload({ env, log: (l) => lines.push(l) })
    expect(result).toMatchObject({ count: 1, skipped: 'failed' })
    expect(result.error).toContain("the CLI (/nonexistent/visualci) isn't installed")
    expect(lines[0]).toContain('nothing reached VisualCI')
  })
})
