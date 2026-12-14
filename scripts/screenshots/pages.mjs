// The pages VisualCI's own screenshots cover, shared by capture.mjs (which takes them) and checks.mjs (which checks
// every one of them for sideways scrolling on a phone). Each area's list is its own pages-<area>.mjs, and what more
// than one of them uses is in pages-common.mjs: add a shot to its area's file, and a new area as a file of its own.

import { ALL } from './pages-common.mjs'
import { siteShots } from './pages-site.mjs'
import { projectShots } from './pages-projects.mjs'
import { buildShots } from './pages-builds.mjs'
import { orgShots } from './pages-org.mjs'

export { CHANGELOG_UNTIL, EMAIL, NOW, readOf, signInEmail } from './pages-common.mjs'

/** The pages: [name, path or async (api) => path, signed in? (true for Ada, or another seeded person's email),
 * variants, and optionally `{ hint }`: the shot is of the window with the hint on the control so labelled open (after
 * `{ unfold }`: clicking the folded page so titled, when the hint is on a page that starts folded), or `{ hover }`: of
 * the window with the mouse on the first element that CSS selector finds and its tooltip open, or
 * `{ action }`: of the window after clicking the button so named, with its toast, or `{ clicks }`: of the window after
 * clicking the buttons (or folded sections' summaries, or `{ role, name }` another role's control) so named, in order, none of which sends anything, or `{ pdfs }`: the Compare two PDFs page after
 * comparing the sample files so named (sample-pdfs.mjs) in the pickers so labelled, or `{ hold }`: the page while its
 * reads are held, `'all'` (who's signed in too: the app's frame and its skeleton) or `'page'` (the page's own loading
 * state). `{ answer }` answers a read in the browser (path, or `<METHOD> <path>` for that method alone → [status, body]), `{ hosts }` gives the page other API and MCP hosts, and `{ patch }` changes the server's
 * answer to one (path, or PAGE_READ for the page's own → its JSON → the JSON the page gets), and `{ alias }` answers the
 * reads under one path from another path's (prefix → prefix), and `{ spinning }` takes the page with its spinner, whose
 * answer says it's still working (the capture waits out every other spinner)]. */
export function pages() {
  return bothThemes([
    ...siteShots(), ...projectShots(), ...buildShots(), ...orgShots(),
    // Loading states, held so they stay (sc-11292): the frame and a skeleton while the first reads finish, then each
    // page's own. Checked, never published (checks/).
    ['checks/loading/frame', '/acme/web/builds/3', true, ALL, { hold: 'all' }],
    ['checks/loading/org', '/acme', true, ALL, { hold: 'page' }],
    ['checks/loading/project', '/acme/web', true, ALL, { hold: 'page' }],
    ['checks/loading/build', '/acme/web/builds/3', true, ALL, { hold: 'page' }],
  ])
}

/** The scales each page is taken at: the app's, which the public gallery publishes, at 1x and again at 2x (`<variant>-2x`)
 * for high-density screens; every other page at 1x. */
export const scalesOf = (name) => (name.startsWith('app/') ? [1, 2] : [1])

/** The snapshot names capture.mjs's screenshots get once visual.sh uploads them under `screenshots/`, without taking
 * any: what `visualci config check --names` checks against visualci.yml's gallery (gallery-names.mjs). */
export function snapshotNames(list = pages()) {
  return list.flatMap(([name, , , variants]) =>
    variants.flatMap((v) => scalesOf(name).map((scale) => `screenshots/${name}/${v}${scale === 2 ? '-2x' : ''}`)),
  )
}

/** The pages, refused when one has a width in only one theme: the public gallery shows each screen in the reader's
 * theme, and a page taken light only showed light screenshots in dark mode (4 Dec 2026, "Org, personal" and
 * "Repositories, search" on visualci.com/screenshots/). */
export function bothThemes(list) {
  const missing = list.flatMap(([name, , , variants]) =>
    [...new Set(variants.map((v) => v.split('-')[0]))].flatMap((width) =>
      ['light', 'dark'].filter((theme) => !variants.includes(`${width}-${theme}`)).map((theme) => `${name} ${width}-${theme}`),
    ),
  )
  if (missing.length) throw new Error(`screenshots in one theme only, add the other: ${missing.join(', ')}`)
  return list
}
