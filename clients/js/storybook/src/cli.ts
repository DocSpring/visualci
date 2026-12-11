#!/usr/bin/env node
// visualci-storybook: screenshot every story and queue it for VisualCI (https://visualci.com/docs/screenshots/storybook/).

import { parseArgs } from 'node:util'
import { parseViewports, run } from './runner.js'

const USAGE = `Usage: visualci-storybook [storybook-static | http://127.0.0.1:6006] [options]

Screenshots every story at each viewport and uploads them with the visualci CLI
(only when VISUALCI_TOKEN is set; the files stay in visualci-snapshots/).

Options:
  --viewports 1280x800,375x812   the viewports (default 1280x800)
  --include 'button--*'          only stories whose id matches (repeatable)
  --exclude '*--loading'         leave out stories whose id matches (repeatable)
  --skip-tag visualci-skip       leave out stories with this tag
  --workers 4                    pages open at once
  --platform chromium-linux      the platform the snapshots belong to
  --no-upload                    queue the screenshots, don't upload them`

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      viewports: { type: 'string' },
      include: { type: 'string', multiple: true },
      exclude: { type: 'string', multiple: true },
      'skip-tag': { type: 'string' },
      workers: { type: 'string' },
      platform: { type: 'string' },
      'no-upload': { type: 'boolean' },
      help: { type: 'boolean', short: 'h' },
    },
  })
  if (values.help) {
    console.log(USAGE)
    return
  }
  const result = await run({
    storybook: positionals[0] ?? 'storybook-static',
    viewports: values.viewports ? parseViewports(values.viewports) : undefined,
    include: values.include,
    exclude: values.exclude,
    skipTag: values['skip-tag'],
    workers: values.workers ? Number(values.workers) : undefined,
    platform: values.platform,
    upload: !values['no-upload'],
  })
  console.error(
    `visualci: ${result.shot} screenshot(s)${result.failed.length ? `, ${result.failed.length} failed to render` : ''}`,
  )
  if (result.failed.length) process.exitCode = 1
}

main().catch((error: Error) => {
  console.error(error.message)
  process.exitCode = 1
})
