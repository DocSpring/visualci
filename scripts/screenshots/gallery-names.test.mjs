// snapshotNames (pages.mjs): the names capture.mjs's screenshots get, which gallery-names.mjs prints for the gallery
// title check (scripts/ci/gallery_titles.sh).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { pages, snapshotNames } from './pages.mjs'

test('every page is named once per variant, and the app again at 2x', () => {
  const names = snapshotNames()
  assert.equal(new Set(names).size, names.length)
  assert.ok(names.includes('screenshots/app/org/settings/1440-light'))
  assert.ok(names.includes('screenshots/app/org/settings/1440-light-2x'))
  assert.ok(names.includes('screenshots/landing/1440-light'))
  assert.ok(!names.includes('screenshots/landing/1440-light-2x'))
  const expected = pages().reduce((n, [name, , , variants]) => n + variants.length * (name.startsWith('app/') ? 2 : 1), 0)
  assert.equal(names.length, expected)
})
