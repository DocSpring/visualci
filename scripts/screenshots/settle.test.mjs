// settler (settle.mjs): our suite's screenshots are taken until two in a row match, and the run says what that cost.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { settler } from './settle.mjs'

/** A page whose captures are these bytes in turn (the last repeats). */
const frames = (...values) => {
  let i = 0
  return () => Promise.resolve(Buffer.from([values[Math.min(i++, values.length - 1)]]))
}

test('keeps the steady capture, and names the pages that took more than two or never settled', async () => {
  const s = settler({})
  assert.deepEqual([...(await s.capture(frames(1, 1), 'still'))], [1])
  assert.deepEqual([...(await s.capture(frames(1, 2, 2), 'loading'))], [2])
  assert.deepEqual([...(await s.capture(frames(1, 2, 3, 4, 5), 'ticking'))], [5])
  const report = s.report()
  assert.match(report, /^Settling: 3 screenshots took [\d.]+ s, of which [\d.]+ s went to captures after the first\./)
  assert.match(report, /Settled after more than two captures: loading \(3\)$/m)
  assert.match(report, /Never settled \(the last capture was kept\): ticking$/m)
})

test('takes one capture with VISUALCI_SETTLE=off', async () => {
  const s = settler({ VISUALCI_SETTLE: 'off' })
  assert.deepEqual([...(await s.capture(frames(1, 2), 'loading'))], [1])
  assert.match(s.report(), /^Settling off: 1 screenshots took/)
})
