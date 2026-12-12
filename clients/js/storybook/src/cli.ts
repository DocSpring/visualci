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
  --story-timeout 30000          ms one story may take to render
  --fail-on-error                exit 1 when a story fails to render (it's
                                 always sent to VisualCI as failed)
  --no-upload                    queue the screenshots, don't upload them
  --no-settle                    one screenshot a story, not until two in a
                                 row match (faster; a story still loading
                                 can then show as a change)`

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
      'story-timeout': { type: 'string' },
      'fail-on-error': { type: 'boolean' },
      'no-upload': { type: 'boolean' },
      'no-settle': { type: 'boolean' },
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
    storyTimeout: values['story-timeout'] ? Number(values['story-timeout']) : undefined,
    platform: values.platform,
    upload: !values['no-upload'],
    settle: !values['no-settle'],
  })
  console.error(
    `visualci: ${result.shot} screenshot(s)${result.failed.length ? `, ${result.failed.length} failed to render` : ''}`,
  )
  // A story that failed shows on VisualCI as a failed snapshot, which fails the build's check there.
  if (result.failed.length && values['fail-on-error']) process.exitCode = 1
}

main().catch((error: Error) => {
  console.error(error.message)
  process.exitCode = 1
})
