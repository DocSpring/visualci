import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { parseViewports, run, select } from '../src/runner.js'

const build = join(dirname(fileURLToPath(import.meta.url)), 'storybook-static')
const index = JSON.parse(readFileSync(join(build, 'index.json'), 'utf8')).entries

describe('select', () => {
  it('takes the stories, not the docs pages or skipped ones, in id order', () => {
    expect(select(Object.values(index), {}).map((s) => s.id)).toEqual([
      'broken--story',
      'button--primary',
      'forms-signup--empty',
      'hang--story',
    ])
  })

  it('filters by id', () => {
    const ids = (o: Parameters<typeof select>[1]) => select(Object.values(index), o).map((s) => s.id)
    expect(ids({ include: ['forms-*'] })).toEqual(['forms-signup--empty'])
    expect(ids({ exclude: ['broken--*', '*--primary', 'hang--*'] })).toEqual(['forms-signup--empty'])
    expect(ids({ skipTag: 'none' })).toContain('forms-signup--skipped')
  })
})

describe('parseViewports', () => {
  it('reads a list', () => {
    expect(parseViewports('1280x800, 375x812')).toEqual([
      { width: 1280, height: 800 },
      { width: 375, height: 812 },
    ])
    expect(() => parseViewports('wide')).toThrow('"wide" isn\'t a viewport')
  })
})

describe('run', () => {
  let snaps: string
  beforeEach(() => {
    snaps = join(mkdtempSync(join(tmpdir(), 'visualci-storybook-')), 'snaps')
    process.env.VISUALCI_SNAPSHOTS_DIR = snaps
  })
  afterEach(() => {
    delete process.env.VISUALCI_SNAPSHOTS_DIR
  })
  const manifest = () =>
    readFileSync(join(snaps, 'manifest.jsonl'), 'utf8')
      .trim()
      .split('\n')
      .map((l) => JSON.parse(l))

  it('shoots every story at each viewport, after its play function, and records a story that threw', async () => {
    const lines: string[] = []
    const result = await run({
      storybook: build,
      viewports: [
        { width: 800, height: 600 },
        { width: 375, height: 600 },
      ],
      platform: 'chromium-test',
      exclude: ['hang--*'],
      upload: false,
      log: (l) => lines.push(l),
    })
    expect(result).toEqual({ shot: 4, failed: ['Broken/Story/375x600', 'Broken/Story/800x600'] })
    const entries = manifest()
    expect(entries.map((e) => e.name).sort()).toEqual([
      'Broken/Story/375x600',
      'Broken/Story/800x600',
      'Button/Primary/375x600',
      'Button/Primary/800x600',
      'Forms/Signup/Empty/375x600',
      'Forms/Signup/Empty/800x600',
    ])
    expect(entries.every((e) => e.platform === 'chromium-test')).toBe(true)
    expect(entries.find((e) => e.name === 'Broken/Story/800x600')).toMatchObject({
      error: 'Cannot read properties of undefined',
      kind: 'image',
    })
    expect(lines.join('\n')).toContain('broken--story failed to render')

    // The play function's red square is in the shot, and a second run's shot is the same bytes (the clock and
    // Math.random are pinned).
    const shot = entries.find((e) => e.name === 'Button/Primary/375x600')
    const first = readFileSync(shot.path)
    const browser = await chromium.launch()
    const page = await browser.newPage()
    const { size, red } = await page.evaluate(async (b64) => {
      const bitmap = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob())
      const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d')!
      context.drawImage(bitmap, 0, 0)
      return { size: [bitmap.width, bitmap.height], red: [...context.getImageData(25, 225, 1, 1).data] }
    }, first.toString('base64'))
    await browser.close()
    expect(size).toEqual([375, 600])
    expect(red).toEqual([255, 0, 0, 255])
    await run({
      storybook: build,
      include: ['button--*'],
      viewports: [{ width: 375, height: 600 }],
      upload: false,
      log: () => {},
    })
    expect(readFileSync(manifest()[0].path)).toEqual(first)
  })

  it('records a story that never renders as failed, and shoots the rest', async () => {
    const result = await run({
      storybook: build,
      include: ['hang--*', 'button--*'],
      storyTimeout: 1000,
      upload: false,
      log: () => {},
    })
    expect(result).toEqual({ shot: 1, failed: ['Hang/Story'] })
    expect(manifest().find((e) => e.name === 'Hang/Story')).toMatchObject({
      error: expect.stringContaining('Timeout 1000ms'),
    })
    expect(manifest().find((e) => e.name === 'Button/Primary')?.path).toBeTruthy()
  })

  it('names the snapshot by its story alone with one viewport', async () => {
    await run({ storybook: build, include: ['button--*'], upload: false, log: () => {} })
    expect(manifest().map((e) => [e.name, e.platform])).toEqual([
      ['Button/Primary', expect.stringMatching(/^chromium-/)],
    ])
  })

  it('names a folder that is no Storybook build', async () => {
    await expect(run({ storybook: tmpdir(), upload: false })).rejects.toThrow("isn't a Storybook build")
  })
})
