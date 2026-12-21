// A build, its snapshots and a pull request's changeset. pages.mjs describes each entry's fields.

import { ALL, NOW, PAGE_READ, WEB, WIDE, snapshot } from './pages-common.mjs'

/** Margaret, admin of Kestrel: a rerun-unstable snapshot and one whose captures never settled (demo/unstable.rs). */
const UNSTABLE_EMAIL = 'margaret@example.com'

/** Evelyn, admin of Lumen: a pull request whose footer change is the same on four docs pages (demo/same_change.rs). */
const SAME_CHANGE_EMAIL = 'evelyn@example.com'

const PAGES_EMAIL = 'mae@example.com'

const BUILD3 = `${WEB}/builds/3`

/** Build 3's snapshot so named, changed by `change`. */
const onBuild3 = (name, change) => ({ [BUILD3]: (d) => ({ ...d, snapshots: d.snapshots.map((s) => (s.name === name ? change(s) : s)) }) })

/** Its first two changed snapshots, each made only of a change a merged pull request approved. */
const matching = (d) => {
  let n = 0
  const matches = { build: 4, branch: 'fix-footer', pr_number: 41, label: "matches PR #41's approved change" }
  return { ...d, snapshots: d.snapshots.map((s) => (s.state === 'changed' && !s.review && n++ < 2 ? { ...s, matches } : s)) }
}

/** A pull request's changeset with its one suite changed by `change`. */
const suite = (change) => ({ [PAGE_READ]: (d) => ({ ...d, suites: d.suites.map(change) }) })

/** The newest build of a branch, for a build the seed adds after the numbered ones. */
const buildOnBranch = (project, branch) => async (api) => {
  const { builds } = await api(`/api/ui/orgs/acme/projects/${project}`)
  const build = builds.find((b) => b.branch === branch)
  if (!build) throw new Error(`no build of ${branch} in ${project}`)
  return `/acme/${project}/builds/${build.number}`
}

/** A snapshot in the newest build of a branch, for a build the seed adds after the numbered ones. */
const onBranch = (project, branch, name) => async (api) => {
  const { builds } = await api(`/api/ui/orgs/acme/projects/${project}`)
  const build = builds.find((b) => b.branch === branch)
  if (!build) throw new Error(`no build of ${branch} in ${project}`)
  return snapshot(project, build.number, name)(api)
}

/** Build 4 shown as following build 3, for the reason `kind`. */
const follows = (kind) => ({
  patch: { '/api/ui/orgs/acme/projects/web/builds/4': (d) => ({ ...d, build: { ...d.build, follows: { build: 3, kind } } }) },
})

// What the renderer says of a PDF it drew with a fallback, of an encrypted one compared by its structure (with what changed
// in it), and of one with no pages (crates/visualci-renderer)
const DRAWN_WARNING = 'no text positions, so pdf_text_patterns masked nothing on page 2: its text is too long'
const ENCRYPTED_WARNING = "encrypted: VisualCI can't open this PDF without its password, so it has no pages to show. It's compared by its structure."
const STRUCTURE_CHANGES = ['Page 1: 612 × 792 pt → 595 × 792 pt']
const EMPTY_WARNING = 'empty: this PDF has no pages.'

/** Build 3 failed as a whole, with the server's error code and its reason. */
const failedAs = (code, error) => (d) => ({ ...d, build: { ...d.build, state: 'failed', conclusion: 'failed', review_state: 'none', error_code: code, error } })
const timedOut = failedAs('timed_out', 'Timed out: no uploads for 60 minutes, so VisualCI closed this build: the CI job most likely stopped before `visualci build finalize`. Re-run the job to send a new build.')
const refused = failedAs('bundle_refused', "A bundle of 214 files was refused: its archive ends early. Send the build again; if it happens again, tell us with `support_send`.")

/** Build 3 allowed to send nothing, which sent nothing: approved automatically. */
const sentNothing = (d) => ({ ...d, snapshots: [], build: { ...d.build, conclusion: 'unchanged', review_state: 'auto_approved', stats: Object.fromEntries(Object.entries(d.build.stats).map(([k, v]) => [k, typeof v === 'number' ? 0 : v])) } })

/** Build 3 as `build` changes it: its pill's tooltip on hover. */
const build3As = (build) => ({ patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, ...build } }) } })

/** Build 3's rows with a hint each (unshot.mjs, sc-12747): the receipt drawn with a warning, an encrypted statement
 * compared by its structure, a text the default branch already has unreviewed, and one the same as build 2. */
const hinted = (d) => {
  const rows = d.snapshots.map((s) =>
    s.name === 'receipt.pdf' ? { ...s, warning: DRAWN_WARNING }
    : s.name === 'cli/help.txt' ? { ...s, on_main_unreviewed: true }
    : s.name === 'dashboard/1440-light' ? { ...s, same_as_build: 2 }
    : s,
  )
  const receipt = d.snapshots.find((s) => s.name === 'receipt.pdf')
  const statement = { ...receipt, id: `${receipt.id}-statement`, name: 'statement.pdf', warning: ENCRYPTED_WARNING, pages: 0, base_pages: 0, changed_pages: 0 }
  return { ...d, snapshots: [...rows, statement] }
}

/** The snapshot page's own read with `snapshot` changed and its pages as `pages` changes them. */
const pageRead = (snapshot, pages = (p) => p) => ({ [PAGE_READ]: (d) => ({ ...d, snapshot: { ...d.snapshot, ...snapshot }, pages: pages(d.pages) }) })

/** A comment from Grace, `minutes` after NOW's hour. */
const comment = (id, body, minutes) => {
  const at = `2026-11-20T14:${String(minutes).padStart(2, '0')}:00Z`
  return { id, author: { kind: 'person', name: 'Grace Hopper', agent: null }, body, created_at: at, updated_at: at }
}

/** Threads on the snapshot's first page: one open, two resolved. */
const threads = (snapshot) => [
  { id: 't-open', snapshot, platform: '', page: 0, side: 'head', anchor: { kind: 'point', x: 0.3, y: 0.2 }, started_in_build: 3, started_in_snapshot: snapshot, resolved: false, resolved_at: null, comments: [comment('c1', 'The total moved left: is that the new layout?', 10)] },
  ...[1, 2].map((i) => ({ id: `t-done-${i}`, snapshot, platform: '', page: 0, side: 'head', anchor: { kind: 'box', x: 0.1, y: 0.5 + i / 10, w: 0.3, h: 0.05 }, started_in_build: 3, started_in_snapshot: snapshot, resolved: true, resolved_at: NOW, comments: [comment(`c-done-${i}`, i === 1 ? 'Tax line is cut off.' : 'Footer overlaps the total.', 20 + i)] })),
]

export function buildShots() {
  return [
    // The default branch's first build: its new snapshots became the baseline, with nothing to review (sc-11290)
    ['app/build/baseline', '/acme/web/builds/1', true, ALL],
    ['app/build/changes', '/acme/web/builds/3', true, ALL],
    ['app/build/approved', '/acme/web/builds/4', true, ALL],
    // Why build 4 shows build 3's result: the same snapshots, no snapshots and the commit covered, none on purpose,
    // and no reason given
    ['app/build/follows/twin', '/acme/web/builds/4', true, ALL, follows('twin')],
    ['app/build/follows/covered', '/acme/web/builds/4', true, ALL, follows('covered')],
    ['app/build/follows/behind', '/acme/web/builds/4', true, ALL, follows('behind')],
    ['app/build/follows/other', '/acme/web/builds/4', true, ALL, follows(null)],
    ['app/build/failed', '/acme/invoices/builds/2', true, ALL],
    // A merge queue build made of two pull requests' approved changes: settled by composition, and it says so
    ['app/build/composed', '/acme/web/builds/10', true, ALL],
    // A build whose gallery publishes a screenshot that visualci.yml's gallery.entries doesn't title: its warning
    ['app/build/gallery-untitled', '/side-project/blog/builds/1', true, ALL],
    // A pull request's build of a branch that left main before #46 merged: #46's changes counted apart, already on main
    ['app/build/already-on-main', '/acme/web/builds/14', true, ALL],
    // Another branch that left main then, with no changes of its own: every change is main's, so it's approved
    ['app/build/all-on-main', buildOnBranch('web', 'footer-links'), true, ALL],
    // A suite CI skipped after a rebase: the branch's pending build isn't in its history, so it waits for a review
    ['app/build/left-out', buildOnBranch('web', 'pricing-copy'), true, ALL],
    // A rejection's note on the whole build (sc-11779): one thread above the snapshots, and Approve resolves it
    ['app/build/review-note', buildOnBranch('web', 'receipt-totals'), true, ALL],
    // Rejected builds say how to clear them (sc-10003): rejected, rejected as flaky, and a rejection a partial build
    // carries from the branch's earlier build
    ['app/build/rejected', buildOnBranch('web', 'signup-button'), true, ALL],
    ['app/build/rejected-flaky', buildOnBranch('web', 'chart-legend'), true, ALL],
    ['app/build/rejected-carried', buildOnBranch('web', 'footer-copy'), true, ALL],
    // A build whose CI runner moved to a newer Ubuntu than its baseline's: the warning says to pin runs-on
    ['app/build/runner-os-changed', buildOnBranch('web', 'runner-upgrade'), true, ALL],
    // The build page's other states (unshot.mjs, sc-12747), build 3's answer changed in the browser (`patch`):
    // - a build whose bundle upload was refused
    // - changes this pull request's build leaves to main's build, which has them unreviewed
    // - two changes made only of approved ones, with Approve all matching
    // - a build allowed to send nothing, which sent nothing (approved automatically)
    // - a local build from a Mac with uncommitted changes
    // - the blog's visualci.yml, as its first build sent it, opened
    ['app/build/error', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: refused } }],
    ['app/build/inherited', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, inherited: { build: 2, branch: 'main', count: 2, note: '2 changes are already on main and unreviewed (build #2)' } } }) } }],
    ['app/build/matching', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: matching } }],
    ['app/build/no-snapshots', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: sentNothing } }],
    ['app/build/local', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, mode: 'local', pr_number: null, environment: 'local-mac', environment_info: { user: 'ada', machine: 'ada-laptop', dirty: true } } }) } }],
    ['app/build/config', '/side-project/blog/builds/1', true, ALL, { clicks: ['visualci.yml'] }],
    // The same change on four snapshots, one row with its count and one approve (sc-12357), and that row opened
    ['app/build/change-group', '/lumen/docs/builds/2', SAME_CHANGE_EMAIL, ALL],
    ['app/build/change-group-open', '/lumen/docs/builds/2', SAME_CHANGE_EMAIL, ALL, { clicks: ['Same change in 4 snapshots'] }],
    // `pages: "1,last"` (sc-12360): the build lists the report that differs only on a left-out page with what the new
    // visualci.yml hides, and the statement's page 3 is "not compared" beside its changed first page
    ['app/build/not-compared', '/almanac/reports/builds/2', PAGES_EMAIL, ALL],
    ['app/snapshot/not-compared', snapshot('reports', 2, 'statement.pdf', 'almanac'), PAGES_EMAIL, ALL],
    ['app/snapshot/image', snapshot('web', 3, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/pdf', snapshot('web', 3, 'receipt.pdf'), true, ALL],
    // The receipt's masked print time, on page 2 (folded: it shows no change), with its hint open (opened by keyboard,
    // so the page has scrolled to it): the window only, the header still at the top
    ['app/snapshot/pdf-masked-hint', snapshot('web', 3, 'receipt.pdf'), true, ALL, { unfold: 'Page 2', hint: 'Masked text' }],
    // A merge queue build's change whose pull request's approval didn't carry: the notice says why
    ['app/snapshot/not-carried', snapshot('web', 6, 'settings/1440-light'), true, ALL],
    // A page within the project's tolerance (37 changed pixels of 200): its label says how close it came
    ['app/snapshot/within-tolerance', snapshot('web', 3, 'pricing/1440-light'), true, ALL],
    // Unstable snapshots (sc-12728), the (?) open: a rerun's likely cause, and captures that never settled
    ['app/snapshot/unstable-cause', snapshot('web', 2, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hint: 'What does unstable mean?' }],
    ['app/snapshot/unstable-capture', snapshot('web', 3, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hint: 'What does unstable mean?' }],
    // A change that came back to the version it had two builds before (A, B, A): flaky?, its tooltip open (sc-12728)
    ['app/snapshot/flaky', snapshot('web', 6, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hover: '.pill:has-text("flaky?")' }],
    // A page that moved from Letter to A4: its size is the change, named as paper sizes, with no boxes
    ['app/snapshot/size-changed', snapshot('invoices', 2, 'invoice_typical.pdf'), true, ALL],
    // A PDF with no pages, whose base had one: "No pages", a change, never a failure
    ['app/snapshot/no-pages', snapshot('invoices', 2, 'credit_note.pdf'), true, ALL],
    // A PDF whose baseline had no pages, and a screenshot this build didn't send (its baseline)
    ['app/snapshot/pages-from-none', snapshot('web', 3, 'receipt.pdf'), true, ALL, { patch: pageRead({}, (pages) => pages.map((p, i) => ({ ...p, op: 'inserted', state: 'changed', head_index: i, base_index: null, base_url: null, base_size: null, overlay_url: null, diff: null }))) }],
    ['app/snapshot/removed', snapshot('web', 3, 'signup/1440-light'), true, ALL],
    // A PDF the test never sent: its error. A change approved in another pull request, this exact version. Ten lines
    // a PDF moved to another page, the first eight listed with Show all. A text snapshot's ignore rule from visualci.yml, opened.
    ['app/snapshot/failed', snapshot('invoices', 2, 'invoice_long.pdf'), true, ALL],
    ['app/snapshot/approved-elsewhere', snapshot('web', 3, 'checkout/1440-light'), true, ALL, { patch: onBuild3('checkout/1440-light', (s) => ({ ...s, approved_elsewhere: { branch: 'fix-footer', pr_number: 41, build: 4, snapshot_id: s.id, approved_by: 'Grace Hopper', approved_at: NOW } })) }],
    ['app/snapshot/moved-lines', snapshot('web', 3, 'receipt.pdf'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, moved_lines: Array.from({ length: 10 }, (_, i) => ({ text: `Line item ${i + 1}: Widget, size ${i + 1}`, from_page: 0, to_page: 1 })) }) } }],
    ['app/snapshot/text-ignore-rule', snapshot('web', 3, 'cli/help.txt'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, snapshot: { ...d.snapshot, ignore_rules: [{ source: 'file', snapshots: 'cli/*.txt', json_paths: [], text_patterns: ['v\\d+\\.\\d+\\.\\d+'] }] } }) }, clicks: ['1 ignore rule applied'] }],
    // A derived picture (visualci.yml `derived`): where it draws each of its screens, outlined with the screen's name.
    // Added: always. Changed: with the Boxes highlight, over the diff's own boxes.
    ['app/snapshot/derived-added', snapshot('site', 2, 'site/pricing'), true, ALL],
    ['app/snapshot/derived-changed', snapshot('site', 2, 'site/landing'), true, ALL],
    // Content a callout pushed down 20 px: the block outlined in green with how far it moved, a reworded line boxed in it.
    ['app/snapshot/moved-block', snapshot('site', 2, 'docs/getting-started'), true, ALL],
    // A real PDF page moved up 23.4 px, a fraction of a pixel: one block found by its ink, the removed rule boxed (sc-12478)
    ['app/snapshot/moved-pdf', snapshot('site', 2, 'press/feature-sheet.pdf'), true, ALL],
    // A paragraph a line longer: its changed lines boxed, everything below one block moved down 61.3 px
    ['app/snapshot/moved-pdf-changed', snapshot('site', 2, 'press/fact-sheet.pdf'), true, ALL],
    // A FAQ's answer panels a shade lighter, under the threshold everywhere: two faint areas, dashed with nothing over the
    // image, each one region in the counts; and the tooltip on hovering one, which says what it is.
    ['app/snapshot/faint-area', snapshot('site', 2, 'docs/faq'), true, ALL],
    ['app/snapshot/faint-area/hover', snapshot('site', 2, 'docs/faq'), true, ALL, { hover: '.faint-area' }],
    // An ignored page in a later build: who ignored it, when, and Remove beside it (#563)
    ['app/snapshot/ignored', onBranch('web', 'receipt-totals', 'receipt.pdf'), true, ALL],
    // The toast after a page action, with Undo: the window only. The action's request is answered in the browser, so
    // the seed doesn't change (capture.mjs `action`)
    ['app/snapshot/ignore-toast', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { action: 'Always ignore changes in these areas' }],
    // A comment being placed: Comment pressed, each review button where it was, and the hint in the page's header where
    // its numbers were (on a phone, on a line of its own) (sc-11140). The window only; nothing is sent (capture.mjs `clicks`)
    ['app/snapshot/placing-comment', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { clicks: ['Comment'] }],
    ['app/snapshot/json', snapshot('web', 3, 'api/orders.json'), true, ALL],
    ['app/snapshot/html', snapshot('web', 3, 'emails/welcome.html'), true, ALL],
    ['app/snapshot/text', snapshot('web', 3, 'cli/help.txt'), true, ALL],
    // Unchanged snapshots (web's build 5, on main, is the same as its baseline): the image, every page or the text,
    // with no views of a change and no highlight
    ['app/snapshot/unchanged-image', snapshot('web', 5, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/unchanged-pdf', snapshot('web', 5, 'receipt.pdf'), true, ALL],
    ['app/snapshot/unchanged-text', snapshot('web', 5, 'cli/help.txt'), true, ALL],
    // A snapshot's history (sc-12364): signup's many builds (rejected on three PRs, approved, inherited, added on
    // main), checkout added once, and invoice_long.pdf, which only ever failed. screenshots_seed.rs checks all three.
    ['app/snapshot/history', async (api) => `${await onBranch('web', 'signup-button', 'signup/1440-light')(api)}/history`, true, ALL],
    ['app/snapshot/history/one', async (api) => `${await snapshot('web', 3, 'checkout/1440-light')(api)}/history`, true, ALL],
    ['app/snapshot/history/empty', async (api) => `${await snapshot('invoices', 2, 'invoice_long.pdf')(api)}/history`, true, ALL],
    // A long history (unshot.mjs, sc-12747), signup's changed in the browser: an approval carried over, one on the base
    // branch, a rejection carried from an earlier build, the oldest image deleted, and only the newest builds listed
    ['app/snapshot/history/long', async (api) => `${await onBranch('web', 'signup-button', 'signup/1440-light')(api)}/history`, true, ALL, {
      patch: {
        [PAGE_READ]: (d) => ({
          ...d,
          more: true,
          steps: d.steps.map((s, i, all) => ({
            ...s,
            decided: [null, { kind: 'carried' }, { kind: 'inherited', build: null }, { kind: 'rejection_carried', build: null }][i] ?? s.decided,
            image: i === all.length - 1 ? null : s.image,
          })),
        }),
      },
    }],
    // The rest of the build and snapshot pages' states (unshot.mjs, sc-12747). The build page's hints on its rows, and
    // its pills' tooltips: auto-approved, superseded, closed, timed out, a first build, and on a snapshot the same as an
    // earlier build
    ['app/build/hints', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: hinted } }],
    ['app/build/auto-approved', '/acme/web/builds/3', true, WIDE, { patch: { [BUILD3]: sentNothing }, hover: '.pill:has-text("auto-approved")' }],
    ['app/build/superseded', '/acme/web/builds/3', true, WIDE, { ...build3As({ review_state: 'superseded' }), hover: '.pill:has-text("superseded")' }],
    // An older build nobody reviewed, behind a newer one on its branch: covered by it, which waits in its place
    ['app/build/covered', '/acme/web/builds/3', true, ALL, { ...build3As({ review_state: 'pending', replaced_by: 4 }), hover: '.pill:has-text("covered by")' }],
    ['app/build/closed', '/acme/web/builds/3', true, WIDE, { ...build3As({ review_state: 'closed' }), hover: '.pill:has-text("closed")' }],
    ['app/build/timed-out', '/acme/web/builds/3', true, WIDE, { patch: { [BUILD3]: timedOut }, hover: '.pill:has-text("timed out")' }],
    ['app/build/baseline/hover', '/acme/web/builds/1', true, WIDE, { hover: '.result .pill:has-text("baseline")' }],
    ['app/snapshot/baseline', snapshot('web', 1, 'dashboard/1440-light'), true, WIDE, { hover: '.pill:has-text("baseline")' }],
    ['app/snapshot/revert', snapshot('web', 3, 'dashboard/1440-light'), true, WIDE, { patch: pageRead({ same_as_build: 2 }), hover: '.pill:has-text("a revert?")' }],
    // A page reviewers approved both ways in turn, again and again: the hint in place of flaky? and a revert?, on the
    // build page's row and on the snapshot page with its tooltip open (a row's link covers its pills)
    ['app/build/switching', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, snapshots: d.snapshots.map((s) => (s.name === 'dashboard/1440-light' ? { ...s, flip_of_build: 2 } : s)) }) } }],
    ['app/snapshot/switching', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { patch: pageRead({ flip_of_build: 2 }), hover: '.pill:has-text("Switches")' }],
    // A large suite compared group by group: 11 of 12 groups unchanged, listed; and a run whose groups all matched
    ['app/build/groups', '/acme/web/builds/3', true, ALL, { ...build3As({ groups: { manifest_matched: false, unchanged_groups: 11, unchanged_snapshots: 540, same_as_build: 2, changed_groups: ['checkout'], unchanged_group_keys: ['', 'account', 'billing', 'dashboard', 'docs', 'emails', 'invoices', 'onboarding', 'pricing', 'settings', 'signup'] } }), clicks: ['Unchanged groups'] }],
    ['app/build/groups-matched', '/acme/web/builds/3', true, ALL, build3As({ groups: { manifest_matched: true, unchanged_groups: 12, unchanged_snapshots: 552, same_as_build: null, changed_groups: [], unchanged_group_keys: [] } })],
    // A PDF drawn with a warning; an encrypted one compared by its structure, with what changed; one with no pages on
    // either side
    ['app/snapshot/warning', snapshot('web', 3, 'receipt.pdf'), true, ALL, { patch: pageRead({ warning: DRAWN_WARNING }) }],
    ['app/snapshot/encrypted', snapshot('web', 3, 'receipt.pdf'), true, ALL, { patch: pageRead({ warning: ENCRYPTED_WARNING, structure_changes: STRUCTURE_CHANGES }, () => []) }],
    ['app/snapshot/empty', snapshot('web', 5, 'receipt.pdf'), true, ALL, { patch: pageRead({ warning: EMPTY_WARNING }, () => []) }],
    // The baseline alone, as it was for this build; images past retention; a review's note being written; the keyboard
    // shortcuts
    ['app/snapshot/base', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=base`, true, ALL],
    ['app/snapshot/expired', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { patch: pageRead({}, (pages) => pages.map((p) => ({ ...p, expired: true }))) }],
    ['app/snapshot/note', snapshot('web', 3, 'dashboard/1440-light'), true, WIDE, { clicks: ['Add note'] }],
    ['app/snapshot/shortcuts', snapshot('web', 3, 'dashboard/1440-light'), true, WIDE, { clicks: ['Keyboard shortcuts'] }],
    // Comment threads on a page: one open, two resolved, opened at a resolved one, each with its reply field
    ['app/snapshot/threads', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?thread=t-done-1`, true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, threads: threads(d.snapshot.id) }) } }],
    // A text snapshot's baseline, whole; with every line; removed in this build; a side whose text isn't kept; and JSON
    // with more changes than it lists
    ['app/snapshot/text-base', snapshot('web', 3, 'cli/help.txt'), true, ALL, { clicks: [{ role: 'radio', name: 'Baseline' }] }],
    ['app/snapshot/text-full', snapshot('web', 3, 'cli/help.txt'), true, ALL, { clicks: ['Show every line'] }],
    ['app/snapshot/text-removed', snapshot('web', 3, 'cli/help.txt'), true, ALL, { patch: pageRead({ state: 'removed' }) }],
    ['app/snapshot/text-missing', snapshot('web', 3, 'cli/help.txt'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, snapshot: { ...d.snapshot, state: 'removed' }, text: { ...d.text, base: null }, pages: d.pages.map((p) => ({ ...p, text_diff: [] })) }) } }],
    ['app/snapshot/json-truncated', snapshot('web', 3, 'api/orders.json'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, text: { ...d.text, json_changes_truncated: true, json_changes: Array.from({ length: 14 }, (_, i) => ({ path: `$.orders[${i}].total`, op: 'changed', before: `${10 + i}.00`, after: `${11 + i}.00` })) } }) }, clicks: ['Show all 14'] }],
    // A pull request's changes against its fork point (#42, web's checkout redesign); its suite before any build has
    // finished comparing (no base or entries yet, as the server sends it); and one with no changes against the base
    ['app/pull', '/acme/web/pulls/42', true, ALL],
    ['app/pull/comparing', '/acme/web/pulls/42', true, ALL, { patch: suite((s) => ({ ...s, finished: false, base_build: null, entries: [], counts: { added: 0, changed: 0, removed: 0 }, pending: 0 })) }],
    ['app/pull/no-changes', '/acme/web/pulls/42', true, ALL, { patch: suite((s) => ({ ...s, entries: [], counts: { added: 0, changed: 0, removed: 0 }, pending: 0 })) }],
    // The slider and diff views, last of the snapshot pages: a ?mode= link is remembered, like the buttons.
    ['app/snapshot/slider', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=slider`, true, ALL],
    // The diff view: its own Highlight, starting with boxes like Side by side.
    ['app/snapshot/diff', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=diff`, true, ALL],
    // The onion skin: this build over the baseline at half opacity, nothing drawn on the images
    ['app/snapshot/onion', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=onion`, true, ALL],
  ]
}
