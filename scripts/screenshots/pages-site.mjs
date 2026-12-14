// The site's pages: the landing page, docs, blog, changelog, pricing and the free tools. pages.mjs describes
// each entry's fields.

import { ALL, QUOTAS_EMAIL } from './pages-common.mjs'

/** The "Used in CI by" row's test list for its shots: DocSpring and Fleetlayer with their logos, and a made-up
 * adopter whose 12,345 stars show as 12.3k. */
const USED_BY_TEST = [
  { name: 'DocSpring', url: 'https://docspring.com', logo: 'docspring.svg', stars: null },
  { name: 'Fleetlayer', url: 'https://fleetlayer.ai', logo: 'fleetlayer.svg', stars: 41 },
  { name: 'Example Charts', url: 'https://example.com', logo: null, stars: 12_345 },
]

export function siteShots() {
  return [
    // The screenshots page's layout, drawn from stand-in screens (sample-gallery.mjs), at desktop only. Outside
    // visualci.yml's published groups (app/, site/): it's checked, never shown on visualci.com.
    ['checks/screenshots-page', '/screenshots/', false, ['1440-light', '1440-dark']],
    ['landing', '/', false, ALL],
    // The "Used in CI by" row, which production hides until an outside project adopts VisualCI: our two, as the list
    // has them, and a made-up adopter with a star count (frontend/src/components/TrustedBy.tsx reads this list)
    ['landing/used-by', '/', false, ALL, { storage: { 'vci-trusted-by-preview': JSON.stringify(USED_BY_TEST) } }],
    // The page a coding agent follows to set VisualCI up, as a browser shows the text file
    ['install-md', '/install.md', false, ALL, { text: true }],
    ['docs/index', '/docs/', false, ALL],
    ['docs/page', '/docs/quick-start/', false, ALL],
    // Local VisualCI's pages: code blocks, and the review screen's screenshots in a page
    ['docs/local', '/docs/local/', false, ALL],
    ['docs/local-review', '/docs/local/review/', false, ALL],
    // README badges: every state and style, from the SVGs a test checks are the server's (sc-8901)
    ['docs/badges', '/docs/badges/', false, ALL],
    // The blog's list (newest first: the order Nathan checks) and a post. Only a post has its title on a row of its
    // own; the list and the docs keep the buttons on the title row.
    ['blog/index', '/blog/', false, ALL],
    ['blog/post', '/blog/weasyprint-case-study/', false, ALL],
    ['changelog', '/changelog/', false, ALL],
    // Plans, credit costs, worked examples and questions (sc-12361); every number comes from the app's plans
    ['pricing', '/pricing/', false, ALL],
    // Compare two PDFs (crates/visualci-wasm in the browser): nothing chosen, two versions of an invoice compared (page 1
    // changed, page 2 the same), and a text file named like a PDF (sample-pdfs.mjs)
    ['tools/compare-pdfs', '/tools/compare-pdfs/', false, ALL],
    ['tools/compare-pdfs/compared', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v2.pdf' } }],
    // The same file twice; other bytes with the same pages; a page added and taken away; a page size changed; the slider
    ['tools/compare-pdfs/identical', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v1.pdf' } }],
    ['tools/compare-pdfs/same-look', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v1-resaved.pdf' } }],
    ['tools/compare-pdfs/page-added', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v2.pdf', 'New PDF': 'invoice-v2-receipt.pdf' } }],
    ['tools/compare-pdfs/page-removed', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v2-receipt.pdf', 'New PDF': 'invoice-v2.pdf' } }],
    ['tools/compare-pdfs/size-changed', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v1-a4.pdf' } }],
    ['tools/compare-pdfs/slider', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v2.pdf' }, clicks: [{ role: 'radio', name: 'Slider' }] }],
    ['tools/compare-pdfs/error', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'notes.pdf' } }],
    ...[
      ['open-source', 'parsekit'],
      ['pool-full', 'openmaps'],
      ['both', 'northwind'],
    ].flatMap(([state, org]) => [
      [`app/quotas/${state}`, `/${org}`, QUOTAS_EMAIL, ALL],
      [`app/quotas/${state}/billing`, `/${org}/billing`, QUOTAS_EMAIL, ALL],
    ]),
  ]
}
