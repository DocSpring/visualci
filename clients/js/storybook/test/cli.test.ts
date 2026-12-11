import { spawnSync } from 'node:child_process'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const here = dirname(fileURLToPath(import.meta.url))
// The built command (CI builds before it tests), as npx runs it
const cli = (...args: string[]) =>
  spawnSync(
    'node',
    [
      join(here, '..', 'dist', 'cli.js'),
      join(here, 'storybook-static'),
      '--include',
      'broken--*',
      '--no-upload',
      ...args,
    ],
    {
      env: { ...process.env, VISUALCI_SNAPSHOTS_DIR: join(mkdtempSync(join(tmpdir(), 'visualci-cli-')), 'snaps') },
      encoding: 'utf8',
    },
  )

describe('visualci-storybook', () => {
  it('exits 0 when a story fails to render, which VisualCI shows as failed', () => {
    const run = cli()
    expect(run.stderr).toContain('1 failed to render')
    expect(run.status).toBe(0)
  })

  it('exits 1 for a failed story with --fail-on-error', () => {
    expect(cli('--fail-on-error').status).toBe(1)
  })
})
