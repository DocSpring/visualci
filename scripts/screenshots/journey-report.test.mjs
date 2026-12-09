// The journeys' report (journey-report.mjs): a deliberately failing journey becomes a failed snapshot naming the
// journey and its page, every screenshot goes up under its journey, and only a dropped connection is retried.
//   node --test   (in scripts/screenshots)
import { strict as assert } from 'node:assert'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { attempt, manifest, retryDropped } from './journey-report.mjs'

test('a failing journey is a failed snapshot, beside the screenshots its steps took', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'journeys-'))
  try {
    const shots = join(dir, 'screenshots')
    await mkdir(join(shots, 'signs-in'), { recursive: true })
    await writeFile(join(shots, 'signs-in', 'site.png'), '')
    await writeFile(join(shots, 'signs-in', 'notes.txt'), '')
    const failuresFile = join(dir, 'failures.jsonl')

    const passed = await attempt('signs-in', async () => {}, { url: () => 'about:blank', failuresFile })
    assert.equal(passed, null)
    const failed = await attempt(
      'breaks-on-purpose',
      async () => {
        throw new Error('the app answered 500\n  at a stack line')
      },
      { url: () => 'https://app.visualci.test/acme', failuresFile },
    )
    assert.equal(failed.error, 'Journey breaks-on-purpose failed at https://app.visualci.test/acme: the app answered 500')

    assert.deepEqual(await manifest(shots, failuresFile), [
      { name: 'journeys/signs-in/site', path: join(shots, 'signs-in', 'site.png'), platform: 'chrome-linux' },
      {
        name: 'journeys/breaks-on-purpose/failed',
        error: 'Journey breaks-on-purpose failed at https://app.visualci.test/acme: the app answered 500',
        kind: 'image',
        platform: 'chrome-linux',
      },
    ])
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
})

test('a run with no failures sends only its screenshots', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'journeys-'))
  try {
    await writeFile(join(dir, 'home.png'), '')
    assert.deepEqual(await manifest(dir, join(dir, 'no-failures.jsonl')), [
      { name: 'journeys/home', path: join(dir, 'home.png'), platform: 'chrome-linux' },
    ])
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
})

test('a dropped connection is tried once more; a wrong answer is not', async () => {
  let calls = 0
  const answer = await retryDropped('initialize', async () => {
    calls += 1
    if (calls === 1) throw new Error('apiRequestContext.post: aborted')
    return 'answered'
  })
  assert.deepEqual([answer, calls], ['answered', 2])

  calls = 0
  await assert.rejects(
    retryDropped('initialize', async () => {
      calls += 1
      throw new Error('the MCP host answered 502')
    }),
    /answered 502/,
  )
  assert.equal(calls, 1)
})
