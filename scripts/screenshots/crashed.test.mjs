// crashed.mjs: a page on the router's error screen fails its capture, and nothing else does.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { refuseCrashed } from './crashed.mjs'

/** A stand-in for Playwright's page: `texts` are the exact texts on it, `pre` its first <pre>. */
const page = (texts, pre = null) => ({
  getByText: (text, { exact }) => ({ count: async () => (exact && texts.includes(text) ? 1 : 0) }),
  locator: () => ({ first: () => ({ textContent: async () => pre }) }),
})

test("the router's error screen fails the capture, with the error when it shows one", async () => {
  await assert.rejects(refuseCrashed(page(['Something went wrong!']), 'app/x/1440-light'), {
    message: 'app/x/1440-light: the page crashed while rendering',
  })
  await assert.rejects(refuseCrashed(page(['Something went wrong!'], ' Too many re-renders. '), 'app/x/1440-light'), {
    message: 'app/x/1440-light: the page crashed while rendering: Too many re-renders.',
  })
})

test("the app's own error message is a state shots show on purpose", async () => {
  await refuseCrashed(page(['Something went wrong', 'Add repositories']), 'app/x/1440-light')
})
