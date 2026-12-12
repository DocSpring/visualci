// Runs the Cypress project with a stub CLI and checks what it queued and sent (pnpm e2e; CI's clients job).
import { execFileSync } from 'node:child_process'
import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import assert from 'node:assert/strict'

const here = import.meta.dirname
const dir = mkdtempSync(join(tmpdir(), 'visualci-cypress-e2e-'))
const snaps = join(dir, 'snaps')
const log = join(dir, 'calls.log')
const cli = join(dir, 'visualci')
writeFileSync(cli, `#!/bin/sh\necho "$*" >> "${log}"\nexit 0\n`)
chmodSync(cli, 0o755)

execFileSync('npx', ['--no-install', 'cypress', 'run', '--browser', 'electron'], {
  cwd: here,
  stdio: 'inherit',
  env: {
    ...process.env,
    VISUALCI_SNAPSHOTS_DIR: snaps,
    VISUALCI_TOKEN: 't',
    VISUALCI_BUILD_ID: '42',
    VISUALCI_CLI: cli,
  },
})

const entries = readFileSync(join(snaps, 'manifest.jsonl'), 'utf8')
  .trim()
  .split('\n')
  .map((l) => JSON.parse(l))
assert.equal(entries.length, 1)
assert.equal(entries[0].name, 'signup/form')
assert.equal(entries[0].threshold, 0.1)
assert.match(entries[0].platform, /^electron-/)
assert.ok(existsSync(entries[0].path), 'the queued file exists')
// It took screenshots until two in a row matched: the first under its name, the second beside it
assert.ok(existsSync(join(here, 'cypress/screenshots/page.cy.js/signup/form~1.png')), 'a second capture was compared')
assert.equal(entries[0].meta?.unsettled_after_captures, undefined, 'a still page settles')
assert.deepEqual(readFileSync(log, 'utf8').trim().split('\n'), [
  `upload --manifest ${join(snaps, 'manifest.jsonl')} --build 42`,
  'build finalize --build 42',
])
console.log('cypress e2e: queued and uploaded', entries[0].path)
