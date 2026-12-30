// Shared by capture.mjs.

/** Throws when the page is the router's own error screen (TanStack Router's default error component, "Something went
 * wrong!"): a page that crashed while rendering. Build 6944 (30 Dec 2026) took 8 such shots of the repository picker
 * and one was approved by mistake. The app's own error message ("Something went wrong", no "!") is a state some shots
 * show on purpose, and doesn't match. */
export async function refuseCrashed(page, name) {
  const crash = page.getByText('Something went wrong!', { exact: true })
  if ((await crash.count()) === 0) return
  const why = await page.locator('pre').first().textContent({ timeout: 1000 }).catch(() => null)
  throw new Error(`${name}: the page crashed while rendering${why ? `: ${why.trim().slice(0, 300)}` : ''}`)
}
