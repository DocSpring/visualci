// Screenshot every story of a Storybook and queue each one for VisualCI: the stories come from its index.json, each
// is opened alone (iframe.html) at every viewport in the list, in Chromium with steady settings, and the screenshots go
// up with the `visualci` CLI when the run ends.

import { createServer, type Server } from 'node:http'
import { createReadStream, existsSync, statSync } from 'node:fs'
import { extname, join, normalize, resolve } from 'node:path'
import { platformFor, queueError, reset, upload, type UploadResult } from '@visualci-com/core'
import { screenshot, stabilize, STEADY_CHROMIUM_ARGS } from '@visualci-com/playwright/screenshot'
import type { Browser, Page } from 'playwright'

export interface Viewport {
  width: number
  height: number
}

export interface RunOptions {
  /** A running Storybook (`http://127.0.0.1:6006`) or a static build's folder (`storybook-static`). */
  storybook: string
  /** Every story is shot at each one. One viewport adds nothing to the names; several add `/<width>x<height>`. */
  viewports?: Viewport[]
  /** Only stories whose id matches one of these (`button--*`, `*--primary`). */
  include?: string[]
  /** Leave out stories whose id matches one of these. */
  exclude?: string[]
  /** Leave out stories with this tag (`visualci-skip` by default): `tags: ['visualci-skip']` in the story. */
  skipTag?: string
  /** Pages open at once. */
  workers?: number
  /** How long one story may take to render and finish its play function, in ms (30 s by default). */
  storyTimeout?: number
  /** Where it ran, with its own baseline (`chromium-linux` by default). */
  platform?: string
  /** Upload when the run ends (the default; nothing is sent without VISUALCI_TOKEN). */
  upload?: boolean
  /** Take screenshots until two in a row match, and send the steady one (the default). */
  settle?: boolean
  /** Launch the browser yourself (a different channel, a remote one); it's left open. */
  browser?: Browser
  log?: (line: string) => void
}

export interface RunResult {
  shot: number
  failed: string[]
  upload?: UploadResult
}

interface Story {
  id: string
  title: string
  name: string
}

interface IndexEntry {
  id: string
  title: string
  name: string
  type?: string
  tags?: string[]
}

export async function run(options: RunOptions): Promise<RunResult> {
  const log = options.log ?? ((line: string) => process.stderr.write(`${line}\n`))
  const viewports = options.viewports?.length ? options.viewports : [{ width: 1280, height: 800 }]
  const platform = options.platform ?? platformFor('chromium')
  const timeout = options.storyTimeout ?? 30_000
  const served = await serve(options.storybook)
  try {
    const stories = select(await fetchIndex(served.url), options)
    if (stories.length === 0) throw new Error(`visualci: no stories to shoot in ${options.storybook}`)
    log(`visualci: ${stories.length} stories at ${viewports.map((v) => `${v.width}x${v.height}`).join(', ')}`)
    reset()
    const browser =
      options.browser ?? (await (await import('playwright')).chromium.launch({ args: STEADY_CHROMIUM_ARGS }))
    try {
      const jobs = stories.flatMap((story) => viewports.map((viewport) => ({ story, viewport })))
      const failed: string[] = []
      let next = 0
      const worker = async () => {
        const context = await browser.newContext({
          deviceScaleFactor: 1,
          timezoneId: 'UTC',
          locale: 'en-US',
          colorScheme: 'light',
          reducedMotion: 'reduce',
        })
        try {
          while (next < jobs.length) {
            const { story, viewport } = jobs[next++]
            const name =
              viewports.length > 1
                ? `${story.title}/${story.name}/${viewport.width}x${viewport.height}`
                : `${story.title}/${story.name}`
            const fail = (error: string) => {
              failed.push(name)
              queueError({ name, platform }, error)
              log(`visualci: ${story.id} failed to render: ${error}`)
            }
            // One story that hangs, or a page that crashes, is that story's failure: the others carry on.
            let page: Page | undefined
            try {
              page = await context.newPage()
              await page.setViewportSize(viewport)
              const error = await open(page, served.url, story.id, timeout)
              if (error) fail(error)
              else await screenshot(page, name, { platform, settle: options.settle })
            } catch (e) {
              fail((e as Error).message.split('\n')[0])
            } finally {
              await page?.close().catch(() => {})
            }
          }
        } finally {
          await context.close()
        }
      }
      await Promise.all(Array.from({ length: Math.max(1, options.workers ?? 4) }, worker))
      // Pages finish in any order: the list is sorted so a run reports the same way each time.
      const result: RunResult = { shot: jobs.length - failed.length, failed: failed.sort() }
      if (options.upload !== false) result.upload = upload()
      return result
    } finally {
      if (!options.browser) await browser.close()
    }
  } finally {
    await served.close()
  }
}

/**
 * Open one story and wait until Storybook has rendered it (its `sb-show-main` class) or shown its error. Returns the
 * error's text, if any.
 */
async function open(page: Page, base: string, id: string, timeout: number): Promise<string | undefined> {
  await stabilize(page)
  await page.goto(`${base}/iframe.html?id=${encodeURIComponent(id)}&viewMode=story`, { timeout })
  const body = page.locator('body.sb-show-main, body.sb-show-errordisplay, body.sb-show-nopreview')
  // Storybook hides the body while it shows an error, so the class is what's waited for.
  await body.waitFor({ state: 'attached', timeout })
  const shown = (await body.getAttribute('class')) ?? ''
  if (shown.includes('sb-show-main')) {
    // The story is on screen, but its play function may still be running: wait for Storybook's render to finish.
    await page.waitForFunction(
      () => {
        const render = (window as { __STORYBOOK_PREVIEW__?: { currentRender?: { phase?: string } } })
          .__STORYBOOK_PREVIEW__?.currentRender
        return !render?.phase || ['completed', 'finished', 'errored', 'aborted'].includes(render.phase)
      },
      undefined,
      { timeout },
    )
    return undefined
  }
  const text =
    (await page
      .locator('#error-message, .sb-errordisplay')
      .first()
      .textContent()
      .catch(() => null)) ?? ''
  // The message's first line: Storybook adds its own advice and the stack after it.
  const message = text.trim().split('\n')[0].trim()
  return message || `Storybook shows ${shown.includes('nopreview') ? 'no preview' : 'an error'} for ${id}`
}

async function fetchIndex(base: string): Promise<IndexEntry[]> {
  // index.json since Storybook 7; stories.json before.
  for (const file of ['index.json', 'stories.json']) {
    const response = await fetch(`${base}/${file}`)
    if (!response.ok) continue
    const body = (await response.json()) as {
      entries?: Record<string, IndexEntry>
      stories?: Record<string, IndexEntry>
    }
    return Object.values(body.entries ?? body.stories ?? {})
  }
  throw new Error(`visualci: ${base} has no index.json: is it a Storybook (7 or later)?`)
}

/** `1280x800,375x812` as viewports. */
export function parseViewports(value: string): Viewport[] {
  return value.split(',').map((v) => {
    const match = /^\s*(\d+)x(\d+)\s*$/.exec(v)
    if (!match) throw new Error(`visualci: ${JSON.stringify(v)} isn't a viewport like 1280x800`)
    return { width: Number(match[1]), height: Number(match[2]) }
  })
}

/** The stories to shoot, in a steady order: docs pages, filtered and skipped stories left out. */
export function select(entries: IndexEntry[], options: Pick<RunOptions, 'include' | 'exclude' | 'skipTag'>): Story[] {
  const skipTag = options.skipTag ?? 'visualci-skip'
  const matches = (patterns: string[] | undefined, id: string) => patterns?.some((p) => glob(p).test(id)) ?? false
  return entries
    .filter((e) => (e.type ?? 'story') === 'story')
    .filter((e) => !e.tags?.includes(skipTag))
    .filter((e) => !options.include?.length || matches(options.include, e.id))
    .filter((e) => !matches(options.exclude, e.id))
    .map(({ id, title, name }) => ({ id, title, name }))
    .sort((a, b) => a.id.localeCompare(b.id))
}

function glob(pattern: string): RegExp {
  return new RegExp(
    `^${pattern
      .split('*')
      .map((p) => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&'))
      .join('.*')}$`,
  )
}

/** A static build is served from a local port for the run; a URL is used as it is. */
async function serve(storybook: string): Promise<{ url: string; close: () => Promise<void> }> {
  if (/^https?:\/\//.test(storybook)) return { url: storybook.replace(/\/+$/, ''), close: async () => {} }
  const root = resolve(storybook)
  if (!existsSync(join(root, 'iframe.html'))) {
    throw new Error(`visualci: ${root} isn't a Storybook build (no iframe.html): run \`storybook build\` first`)
  }
  const server: Server = createServer((request, response) => {
    const path = normalize(decodeURIComponent(new URL(request.url ?? '/', 'http://x').pathname))
    let file = join(root, path)
    if (!file.startsWith(root)) {
      response.writeHead(403).end()
      return
    }
    if (existsSync(file) && statSync(file).isDirectory()) file = join(file, 'index.html')
    if (!existsSync(file)) {
      response.writeHead(404).end()
      return
    }
    response.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' })
    createReadStream(file).pipe(response)
  })
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done))
  const address = server.address()
  const port = typeof address === 'object' && address ? address.port : 0
  return {
    url: `http://127.0.0.1:${port}`,
    close: () => new Promise<void>((done) => server.close(() => done())),
  }
}

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.css': 'text/css',
  '.json': 'application/json',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
  '.ico': 'image/x-icon',
}
