import { execFileSync } from 'node:child_process'
import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium, type Browser } from '@playwright/test'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { screenshot, stabilize } from '../src/screenshot.js'

const here = dirname(fileURLToPath(import.meta.url))

function folder() {
  const dir = mkdtempSync(join(tmpdir(), 'visualci-playwright-'))
  const manifest = () =>
    readFileSync(join(dir, 'snaps', 'manifest.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map((l) => JSON.parse(l))
  return { dir, snaps: join(dir, 'snaps'), manifest }
}

let browser: Browser
beforeAll(async () => {
  browser = await chromium.launch()
})
afterAll(async () => {
  await browser.close()
})

/** The colour of one pixel of a PNG, read in the browser. */
async function pixel(png: Buffer, x: number, y: number): Promise<number[]> {
  const page = await browser.newPage()
  const rgba = await page.evaluate(
    async ({ src, x, y }) => {
      const img = new Image()
      img.src = src
      await img.decode()
      const canvas = document.createElement('canvas')
      canvas.width = img.width
      canvas.height = img.height
      const ctx = canvas.getContext('2d')!
      ctx.drawImage(img, 0, 0)
      return [...ctx.getImageData(x, y, 1, 1).data]
    },
    { src: `data:image/png;base64,${png.toString('base64')}`, x, y },
  )
  await page.close()
  return rgba
}

describe('screenshot', () => {
  it('queues a steady screenshot with masked selectors covered', async () => {
    const { snaps, manifest } = folder()
    process.env.VISUALCI_SNAPSHOTS_DIR = snaps
    const page = await browser.newPage({ viewport: { width: 200, height: 100 } })
    await page.setContent(
      '<style>body { margin: 0; background: #fff } .live { position: absolute; left: 10px; top: 10px; width: 50px; height: 20px; background: #00f }</style><div class="live"></div>',
    )
    const path = await screenshot(page, 'widgets/live', { mask: ['.live'] })
    await page.close()
    expect(manifest()).toEqual([{ name: 'widgets/live', path, platform: expect.stringMatching(/^chromium-/) }])
    const png = readFileSync(path)
    expect(await pixel(png, 30, 20)).toEqual([255, 0, 255, 255]) // Playwright's mask colour, over the blue box
    expect(await pixel(png, 150, 50)).toEqual([255, 255, 255, 255])
    delete process.env.VISUALCI_SNAPSHOTS_DIR
  })

  it('waits for a slow lazy image far below the first screen', async () => {
    const { snaps } = folder()
    process.env.VISUALCI_SNAPSHOTS_DIR = snaps
    const page = await browser.newPage({ viewport: { width: 200, height: 100 } })
    // A red 1x1 PNG, sent after half a second
    const red = Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==',
      'base64',
    )
    await page.route('http://visualci.test/red.png', async (route) => {
      await new Promise((done) => setTimeout(done, 500))
      await route.fulfill({ body: red, contentType: 'image/png' })
    })
    await page.route('http://visualci.test/', (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: '<body style="margin:0"><div style="height:2000px"></div><img src="red.png" loading="lazy" width="200" height="50" style="display:block"></body>',
      }),
    )
    await page.goto('http://visualci.test/')
    const path = await screenshot(page, 'lazy')
    await page.close()
    expect(await pixel(readFileSync(path), 100, 2025)).toEqual([255, 0, 0, 255])
    delete process.env.VISUALCI_SNAPSHOTS_DIR
  })

  it('says when a page never settled between captures, and takes one capture with settle off', async () => {
    const { snaps, manifest } = folder()
    process.env.VISUALCI_SNAPSHOTS_DIR = snaps
    const page = await browser.newPage({ viewport: { width: 200, height: 100 } })
    // A counter that changes every few milliseconds: no two captures match
    await page.setContent(
      '<p id="n">0</p><script>let i = 0; setInterval(() => { document.getElementById("n").textContent = ++i }, 5)</script>',
    )
    const started = Date.now()
    const path = await screenshot(page, 'ticking')
    const settling = Date.now() - started
    await screenshot(page, 'ticking-once', { settle: false })
    await page.close()
    const [ticking, once] = manifest()
    expect(ticking).toEqual({
      name: 'ticking',
      path,
      platform: expect.any(String),
      meta: { unsettled_after_captures: 5 },
    })
    expect(once.meta).toBeUndefined()
    expect(settling).toBeGreaterThanOrEqual(850) // its waits: 100, 250 and 500 ms
    delete process.env.VISUALCI_SNAPSHOTS_DIR
  })

  it('pins the clock and Math.random', async () => {
    const page = await browser.newPage()
    await stabilize(page, { time: '2026-03-01T09:30:00Z' })
    await page.goto('data:text/html,<p>steady</p>')
    const read = () => page.evaluate(() => [new Date().toISOString(), Math.random()])
    const first = await read()
    await page.reload()
    expect(await read()).toEqual(first)
    expect(first[0]).toBe('2026-03-01T09:30:00.000Z')
    await page.close()
  })
})

describe('the fixture and reporter, in a Playwright run', () => {
  it('queues the screenshot under the project and uploads it when the run ends', () => {
    const { dir, snaps, manifest } = folder()
    const log = join(dir, 'calls.log')
    const cli = join(dir, 'visualci')
    writeFileSync(cli, `#!/bin/sh\necho "$*" >> "${log}"\nexit 0\n`)
    chmodSync(cli, 0o755)
    // A file from an earlier run, which the reporter clears when the run starts
    execFileSync('mkdir', ['-p', join(snaps, 'files')])
    writeFileSync(join(snaps, 'files', 'stale.png'), '')
    const env = {
      ...process.env,
      VISUALCI_SNAPSHOTS_DIR: snaps,
      VISUALCI_TOKEN: 't',
      VISUALCI_BUILD_ID: '42',
      VISUALCI_CLI: cli,
    }
    const bin = join(here, '..', 'node_modules', '.bin', 'playwright')
    execFileSync(bin, ['test', '-c', join(here, 'e2e', 'playwright.config.ts')], { env, stdio: 'pipe' })
    expect(existsSync(join(snaps, 'files', 'stale.png'))).toBe(false)
    const [entry] = manifest()
    expect(entry).toMatchObject({ name: 'signup/form', threshold: 0.1, platform: expect.stringMatching(/^chromium-/) })
    expect(readFileSync(log, 'utf8').trim().split('\n')).toEqual([
      `upload --manifest ${join(snaps, 'manifest.jsonl')} --build 42`,
      'build finalize --build 42',
    ])
  })
})
