// The prices and credit costs in the site's Markdown: `{{pricing.<name>}}` in a page is filled in from
// src/lib/pricing.json, which app/tests/pricing_catalogue.rs writes from the app's plans and costs. The numbers are
// written once, in the app (sc-12361). An unknown name fails the build.
import pricing from '../src/lib/pricing.json' with { type: 'json' }

const n = (v) => v.toLocaleString('en-US')
const dollars = (cents) => `$${n(cents / 100)}`
const c = pricing.credits

/** A worked example: a suite's screenshots, its builds a month, and how many screenshots change in a build. */
const EXAMPLES = [
  { screenshots: 200, builds: 100, changed: 5 },
  { screenshots: 400, builds: 300, changed: 10 },
]
const PDF_EXAMPLE = { pdfs: 50, pages: 4, builds: 100, changed: 2 }

/** Credits a month for a screenshot suite: each screenshot checked, plus an image diff for each one that changed. */
const screenshotCredits = ({ screenshots, builds, changed }) =>
  builds * (screenshots * c.snapshot_check + changed * c.image_diff)

/** Credits a month for PDFs: each checked; a changed PDF's pages drawn again, with one image diff for its changed page.
 * The pages' text diffs cost nothing. */
const pdfCredits = ({ pdfs, pages, builds, changed }) =>
  builds * (pdfs * c.snapshot_check + changed * (pages * c.rendered_page + c.image_diff))

/** Which plan covers a month's credits. */
const planFor = (credits) =>
  credits <= pricing.free.included_credits
    ? 'Free'
    : credits <= pricing.team.included_credits
      ? `Team (${dollars(pricing.team.price_cents)})`
      : 'Team and packs'

/** Four columns, so a phone shows the credits and the plan without scrolling: what each suite does goes in its first
 * cell. */
function examples() {
  const rows = EXAMPLES.map((e) => {
    const credits = screenshotCredits(e)
    const suite = `${n(e.builds)} builds a month of ${n(e.screenshots)} screenshots. ${n(e.changed)} change in each.`
    return `| ${suite} | ${n(e.screenshots * e.builds)} | ${n(credits)} | ${planFor(credits)} |`
  })
  const p = PDF_EXAMPLE
  const pdf = pdfCredits(p)
  const suite = `${n(p.builds)} builds a month of ${n(p.pdfs)} PDFs. Each has ${n(p.pages)} pages, and one page changes in ${n(p.changed)} of them.`
  rows.push(`| ${suite} | ${n(p.pdfs * p.pages * p.builds)} | ${n(pdf)} | ${planFor(pdf)} |`)
  return [
    '| Suite | Screenshots or pages a month | Credits a month | Plan |',
    '| --- | --- | --- | --- |',
    ...rows,
  ].join('\n')
}

const VALUES = {
  free_credits: n(pricing.free.included_credits),
  team_price: dollars(pricing.team.price_cents),
  team_credits: n(pricing.team.included_credits),
  pack_price: dollars(pricing.pack.price_cents),
  pack_credits: n(pricing.pack.credits),
  pack_reload_below: n(pricing.pack.reload_below),
  pack_max_auto_reload: n(pricing.pack.max_auto_reload_packs),
  open_source_pool: n(pricing.open_source_pool),
  credits_snapshot_check: n(c.snapshot_check),
  credits_group_check: n(c.group_check),
  credits_text_diff: n(c.text_diff),
  credits_image_diff: n(c.image_diff),
  credits_rendered_page: n(c.rendered_page),
}

/** `text` with every `{{pricing.<name>}}` filled in. `where` names the file for an unknown name's error. */
export function fillPricing(text, where = 'a page') {
  return text.replace(/\{\{pricing\.(\w+)((?::\d+)*)\}\}/g, (_, name, args) => {
    const [a, b] = args.split(':').slice(1).map(Number)
    if (name === 'examples') return examples()
    // At most what `a` screenshots a month with `b` changes cost: each checked, each change an image diff
    if (name === 'screenshot_credits' && b !== undefined) return n(a * c.snapshot_check + b * c.image_diff)
    // At most what `a` PDF pages a month cost if every one were new and changed, each its own document
    if (name === 'pdf_page_credits' && a !== undefined) return n(a * (c.rendered_page + c.image_diff + c.snapshot_check))
    if (!(name in VALUES) || args) throw new Error(`${where} names {{pricing.${name}${args}}}, which scripts/pricing.mjs doesn't know`)
    return VALUES[name]
  })
}
