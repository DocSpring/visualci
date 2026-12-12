// The queue the test-side packages share (@visualci-com/playwright, @visualci-com/cypress, @visualci-com/storybook), shaped like
// the Ruby client: tests queue snapshots while they run, and the `visualci` CLI uploads them when the run ends.
//
// Each snapshot is a file in the run's folder (`visualci-snapshots`, or VISUALCI_SNAPSHOTS_DIR) and a line in its
// `manifest.jsonl`, the format `visualci upload --manifest` reads. Parallel workers append to it safely: one short
// line per write. A later line with the same name and platform replaces an earlier one, so a retried test's last
// screenshot is the one sent.

import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, extname, join, resolve } from 'node:path'

export { SETTLE_WAITS_MS, captureMeta, steady, type Steady } from './steady.js'

export interface Snapshot {
  /** The snapshot's name on VisualCI. Slashes group snapshots (`signup/dark`). */
  name: string
  /** Where it ran (`chromium-linux`): each platform has its own baseline. */
  platform?: string
  /** How different a pixel's colour must be to count, 0 to 1. */
  threshold?: number
  /** Anything else the snapshot carries for VisualCI, such as `derived_rects`. */
  meta?: Record<string, unknown>
}

type Env = Record<string, string | undefined>

/** Whether runs upload: VISUALCI_TOKEN is set and VISUALCI_DISABLED isn't. */
export function enabled(env: Env = process.env): boolean {
  return Boolean(env.VISUALCI_TOKEN) && !env.VISUALCI_DISABLED
}

/** The run's folder: VISUALCI_SNAPSHOTS_DIR, or `visualci-snapshots` in the working directory. */
export function runDir(env: Env = process.env): string {
  return resolve(env.VISUALCI_SNAPSHOTS_DIR || 'visualci-snapshots')
}

export function manifestPath(env: Env = process.env): string {
  return join(runDir(env), 'manifest.jsonl')
}

/** `chromium-linux`, `webkit-mac`, `firefox-windows`: a browser (or a Playwright project) on this machine's OS. */
export function platformFor(browser: string, os: string = process.platform): string {
  const system = os === 'darwin' ? 'mac' : os === 'win32' ? 'windows' : os
  const slug = browser
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')
  return `${slug || 'browser'}-${system}`
}

function segments(value: string): string[] {
  return value
    .split('/')
    .map((p) => p.trim().replace(/[^A-Za-z0-9._ -]+/g, '_'))
    .filter((p) => p && p !== '.' && p !== '..')
}

/**
 * A snapshot name as a relative file path: its slashes become folders, and nothing climbs out of the run's folder. A
 * hash of the raw name ends it, so names that clean up the same (`a?b` and `a!b`) or differ only in case (on macOS and
 * Windows) never share a file.
 */
export function fileName(name: string, extension: string): string {
  const parts = segments(name)
  if (parts.length === 0) throw new Error(`visualci: ${JSON.stringify(name)} isn't a snapshot name`)
  const hash = createHash('sha256').update(name).digest('hex').slice(0, 8)
  return `${parts.join('/')}-${hash}${extension}`
}

/**
 * Queue a snapshot: `file` is the image's bytes, or the path of a file to copy (the test may delete its own). Returns
 * the queued file's path.
 */
export function queue(snapshot: Snapshot, file: Uint8Array | string, env: Env = process.env): string {
  if (!snapshot.name.trim()) throw new Error('visualci: a snapshot needs a name')
  const extension = typeof file === 'string' ? extname(file) || '.png' : '.png'
  const platform = snapshot.platform ?? ''
  const folder = segments(platform).join('_') || 'default'
  const path = join(runDir(env), 'files', folder, fileName(snapshot.name, extension))
  mkdirSync(dirname(path), { recursive: true })
  if (typeof file === 'string') copyFileSync(file, path)
  else writeFileSync(path, file)
  append({ name: snapshot.name, path, platform, threshold: snapshot.threshold, meta: snapshot.meta }, env)
  return path
}

/**
 * Queue a snapshot whose test failed before it could take it (a story that threw, a page that never loaded): it's
 * sent as failed, with the message, rather than read as removed.
 */
export function queueError(snapshot: Snapshot, message: string, env: Env = process.env): void {
  append({ name: snapshot.name, platform: snapshot.platform ?? '', error: message, kind: 'image' }, env)
}

function append(entry: Record<string, unknown>, env: Env): void {
  mkdirSync(runDir(env), { recursive: true })
  appendFileSync(manifestPath(env), `${JSON.stringify(entry)}\n`)
}

/** How many snapshots are queued (distinct names and platforms). */
export function queued(env: Env = process.env): number {
  if (!existsSync(manifestPath(env))) return 0
  const keys = new Set<string>()
  for (const line of readFileSync(manifestPath(env), 'utf8').split('\n')) {
    if (!line.trim()) continue
    const e = JSON.parse(line) as { name: string; platform?: string }
    keys.add(`${e.platform ?? ''}\0${e.name}`)
  }
  return keys.size
}

/** Empty the run's folder: call it when a run starts, so a snapshot an earlier run took isn't sent again. */
export function reset(env: Env = process.env): void {
  rmSync(runDir(env), { recursive: true, force: true })
}

export interface UploadOptions {
  /**
   * This process's shard, from 0, when the build was created with `visualci build create --shards N`: VISUALCI_SHARD or
   * CircleCI's CIRCLE_NODE_INDEX by default.
   */
  shard?: number
  env?: Env
  /** Where the CLI's progress goes (stderr by default). */
  log?: (line: string) => void
}

export interface UploadResult {
  /** The build the snapshots went to; none when nothing was sent. */
  build?: string
  count: number
  /** Why nothing was sent: no snapshots, no VISUALCI_TOKEN, or the CLI failed (`error` says how). */
  skipped?: 'nothing queued' | 'no token' | 'failed'
  error?: string
}

/**
 * Upload the queued snapshots with the `visualci` CLI and finalize this process's part of the build. A failure (no
 * CLI, a network error, a bad token) is logged, never thrown: the tests' own result stands, and the build on VisualCI
 * shows what arrived. The build is
 * VISUALCI_BUILD_ID (CI creates it with `visualci build create`, once for every shard); without one, a local build is
 * created, so a laptop's run is compared with the baseline too. The CLI is VISUALCI_CLI, or `visualci` on the PATH.
 */
export function upload(options: UploadOptions = {}): UploadResult {
  const env = options.env ?? process.env
  const log = options.log ?? ((line: string) => process.stderr.write(`${line}\n`))
  const count = queued(env)
  if (count === 0) return { count, skipped: 'nothing queued' }
  if (!enabled(env)) {
    log(`visualci: ${count} snapshot(s) in ${runDir(env)}; set VISUALCI_TOKEN to upload them`)
    return { count, skipped: 'no token' }
  }
  const cli = env.VISUALCI_CLI || 'visualci'
  const run = (args: string[]) => runCli(cli, args, env)
  try {
    const build = env.VISUALCI_BUILD_ID || lastLine(run(['build', 'create', '--mode', 'local', '--subset']))
    run(['upload', '--manifest', manifestPath(env), '--build', build])
    const index = env.VISUALCI_SHARD || env.CIRCLE_NODE_INDEX
    const shard = options.shard ?? (index ? Number(index) : undefined)
    run(['build', 'finalize', '--build', build, ...(shard === undefined ? [] : ['--shard', String(shard)])])
    log(`visualci: uploaded ${count} snapshot(s) to build ${build}`)
    return { build, count }
  } catch (e) {
    const error = (e as Error).message
    log(`${error}. The ${count} snapshot(s) are in ${runDir(env)}; nothing reached VisualCI`)
    return { count, skipped: 'failed', error }
  }
}

function runCli(cli: string, args: string[], env: Env): string {
  try {
    return execFileSync(cli, args, {
      env: env as NodeJS.ProcessEnv,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'inherit'],
    })
  } catch (e) {
    const error = e as NodeJS.ErrnoException & { status?: number }
    if (error.code === 'ENOENT') {
      throw new Error(
        `visualci: the CLI (${cli}) isn't installed: see https://visualci.com/docs/quick-start/, or set VISUALCI_CLI`,
      )
    }
    throw new Error(`visualci: \`${cli} ${args.slice(0, 2).join(' ')}\` failed (exit ${error.status ?? '?'})`)
  }
}

function lastLine(output: string): string {
  const line = output.trim().split('\n').pop()?.trim()
  if (!line) throw new Error('visualci: `visualci build create` printed no build id')
  return line
}
