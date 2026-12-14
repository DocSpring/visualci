// The reads a shot changes in the browser, before its page loads (capture.mjs): `hold`, `answer`, `patch` and `alias`,
// as pages.mjs describes them.

import { readOf } from './pages.mjs'

/** Route the reads of the page at `path` as the shot asks. */
export async function routeReads(page, shot, path) {
  // A held read is never answered, so the page stays as it is while it loads
  if (shot.hold) {
    await page.route(
      (url) => url.pathname.startsWith('/api/ui/') && (shot.hold === 'all' || url.pathname !== '/api/ui/me'),
      () => {},
    )
  }
  // A read answered in the browser (`shot.answer`: path → [status, body]), for a page whose answer depends on the
  // server's clock (a code's seconds left), which the shot's fixed clock doesn't reach. A key that starts with a method
  // (`PATCH /api/...`) answers only that method, so a save can fail where the page's own read of the path loads.
  for (const [key, [status, body]] of Object.entries(shot.answer ?? {})) {
    const [method, read] = answerKey(key)
    await page.route(
      (url) => url.pathname === read,
      (route) =>
        method && route.request().method() !== method
          ? route.fallback()
          : route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) }),
    )
  }
  // A read changed on its way to the page (`shot.patch`: path, or PAGE_READ for the page's own → (its JSON) → the JSON
  // the page gets), for a state the seed's data doesn't hold, such as a project with no builds yet
  for (const [key, change] of Object.entries(shot.patch ?? {})) {
    await page.route(
      (url) => url.pathname === readOf(key, path),
      async (route) => {
        if (route.request().method() !== 'GET') return route.fallback()
        const response = await route.fetch()
        await route.fulfill({ response, json: change(await response.json()) })
      },
    )
  }
  // Reads under one path answered from another's (`shot.alias`: prefix → prefix), for a page the seed has no data for,
  // such as the public demo project's, shown with a public project the seed has
  for (const [from, to] of Object.entries(shot.alias ?? {})) {
    await page.route(
      (url) => url.pathname === from || url.pathname.startsWith(`${from}/`),
      async (route) => {
        const url = new URL(route.request().url())
        url.pathname = to + url.pathname.slice(from.length)
        await route.fulfill({ response: await route.fetch({ url: url.toString() }) })
      },
    )
  }
}

/** An answer's key as [method or null, path]: `PATCH /api/ui/...`, or a path for every method. */
export const answerKey = (key) => (key.includes(' ') ? key.split(' ') : [null, key])
