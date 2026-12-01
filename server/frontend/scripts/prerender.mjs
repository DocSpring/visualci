// After `vite build` (the browser bundles) and `vite build --ssr` (the renderers, in dist-ssr):
//
// - puts the landing page's server-rendered HTML into dist/landing.html;
// - renders every docs page (content/docs/**/*.md, in the order of src/docs/nav.ts) to dist/docs/<slug>/index.html,
//   and writes its Markdown copy to dist/docs/<slug>.md, for agents;
// - writes dist/llms.txt (content/llms-header.md, then every docs page) and dist/llms-full.txt (every page in full).
//
// Fails on anything missing (a placeholder, a page's title or description, a sidebar entry without a file), so a broken
// build never ships a blank page.
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { Marked } from 'marked'

const SITE = 'https://visualci.com'
const root = fileURLToPath(new URL('..', import.meta.url))
const dist = join(root, 'dist')

function fill(html, placeholder, value, file) {
  if (!html.includes(placeholder)) throw new Error(`${file} has no ${placeholder}`)
  return html.split(placeholder).join(value)
}

// ---- Landing page

const { render } = await import(pathToFileURL(join(root, 'dist-ssr/landing-server.js')).href)
{
  const file = join(dist, 'landing.html')
  const body = render()
  if (body.length < 1000) throw new Error(`the landing page rendered only ${body.length} characters`)
  await writeFile(file, fill(await readFile(file, 'utf8'), '<!--landing-->', body, file))
  console.log(`prerendered dist/landing.html (${body.length} characters of HTML)`)
}

// ---- Docs

const docsServer = await import(pathToFileURL(join(root, 'dist-ssr/docs-server.js')).href)
const { renderDoc, docsSections, docsPath, docsMarkdownPath } = docsServer
const contentDir = join(root, 'content/docs')

/** `---` front matter with `key: value` lines, then the body. */
function parsePage(slug, source) {
  const match = source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/)
  if (!match) throw new Error(`content/docs/${slug}.md has no front matter`)
  const meta = {}
  for (const line of match[1].split('\n')) {
    const kv = line.match(/^(\w+):\s*(.*)$/)
    if (kv) meta[kv[1]] = kv[2].replace(/^"(.*)"$/, '$1')
  }
  for (const key of ['title', 'description']) {
    if (!meta[key]) throw new Error(`content/docs/${slug}.md has no ${key}`)
  }
  return { slug, title: meta.title, description: meta.description, body: match[2].trim() }
}

async function markdownFiles(dir) {
  const out = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...(await markdownFiles(path)))
    else if (entry.name.endsWith('.md')) out.push(relative(contentDir, path).replace(/\.md$/, ''))
  }
  return out
}

const slugs = docsSections.flatMap((s) => s.slugs)
const files = await markdownFiles(contentDir)
for (const slug of slugs) {
  if (!files.includes(slug)) throw new Error(`src/docs/nav.ts lists ${slug}, but content/docs/${slug}.md is missing`)
}
for (const file of files) {
  if (!slugs.includes(file)) throw new Error(`content/docs/${file}.md isn't in the sidebar (src/docs/nav.ts)`)
}
const pages = await Promise.all(
  slugs.map(async (slug) => parsePage(slug, await readFile(join(contentDir, `${slug}.md`), 'utf8'))),
)
const bySlug = new Map(pages.map((p) => [p.slug, p]))
const nav = docsSections.map((s) => ({
  title: s.title,
  pages: s.slugs.map((slug) => ({ slug, title: bySlug.get(slug).title })),
}))

// Headings get ids (from their text), so a section can be linked: /docs/agents/#the-review-loop.
const headingId = (text) =>
  text
    .toLowerCase()
    .replace(/<[^>]+>/g, '')
    .replace(/&[a-z]+;/g, '')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')
const marked = new Marked({
  gfm: true,
  renderer: {
    heading({ tokens, depth }) {
      const inner = this.parser.parseInline(tokens)
      const id = headingId(inner)
      return `<h${depth} id="${id}"><a class="docs-anchor" href="#${id}">${inner}</a></h${depth}>\n`
    },
  },
})

// The Markdown copy links to other pages' Markdown copies, with full URLs, so an agent can follow them.
const absoluteLinks = (body) =>
  body.replace(/\]\(\/docs\/([^)#]*?)\/?(#[^)]*)?\)/g, (_, path, hash = '') => {
    const slug = path === '' ? 'index' : path
    return `](${SITE}${docsMarkdownPath(slug)}${hash})`
  }).replace(/\]\(\/(?!\/)/g, `](${SITE}/`)

const markdownCopy = (page) =>
  [
    `# ${page.title}`,
    `> ${page.description}`,
    `Source: ${SITE}${docsPath(page.slug)}\nAll of VisualCI's documentation: ${SITE}/llms.txt`,
    absoluteLinks(page.body),
  ].join('\n\n') + '\n'

const escapeAttr = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;')
const template = await readFile(join(dist, 'docs.html'), 'utf8')
for (const page of pages) {
  const data = {
    slug: page.slug,
    title: page.title,
    description: page.description,
    html: await marked.parse(page.body),
    nav,
  }
  const body = renderDoc(data)
  // `<` is escaped so the JSON can't end its script tag early.
  const json = JSON.stringify(data).replace(/</g, '\\u003c')
  let html = template
  html = fill(html, '<!--docs-->', body, 'docs.html')
  html = fill(html, '<!--docs-title-->', escapeAttr(`${page.title} · VisualCI docs`), 'docs.html')
  html = fill(html, '<!--docs-description-->', escapeAttr(page.description), 'docs.html')
  html = fill(html, '<!--docs-markdown-->', docsMarkdownPath(page.slug), 'docs.html')
  html = fill(html, '<!--docs-og-title-->', escapeAttr(`${page.title} · VisualCI docs`), 'docs.html')
  html = fill(html, '<!--docs-og-description-->', escapeAttr(page.description), 'docs.html')
  html = fill(html, '<!--docs-url-->', `${SITE}${docsPath(page.slug)}`, 'docs.html')
  html = fill(html, '<!--docs-data-->', `<script id="docs-data" type="application/json">${json}</script>`, 'docs.html')
  const htmlFile = page.slug === 'index' ? join(dist, 'docs/index.html') : join(dist, 'docs', page.slug, 'index.html')
  await mkdir(dirname(htmlFile), { recursive: true })
  await writeFile(htmlFile, html)
  const mdFile = join(dist, 'docs', `${page.slug}.md`)
  await mkdir(dirname(mdFile), { recursive: true })
  await writeFile(mdFile, markdownCopy(page))
}
// ---- Pages outside the docs (content/pages: the privacy policy, the terms): the docs' design without the sidebar,
// at /<slug>/ with a Markdown copy at /<slug>.md. They're not in the sidebar or llms.txt's docs list.
const standalone = []
for (const file of (await readdir(join(root, 'content/pages'))).filter((f) => f.endsWith('.md')).sort()) {
  const slug = file.replace(/\.md$/, '')
  standalone.push(parsePage(slug, await readFile(join(root, 'content/pages', file), 'utf8')))
}
for (const page of standalone) {
  const markdown = `/${page.slug}.md`
  const data = { slug: page.slug, title: page.title, description: page.description, html: await marked.parse(page.body), nav: [], markdown }
  const json = JSON.stringify(data).replace(/</g, '\\u003c')
  let html = template
  html = fill(html, '<!--docs-->', renderDoc(data), 'docs.html')
  html = fill(html, '<!--docs-title-->', escapeAttr(`${page.title} · VisualCI`), 'docs.html')
  html = fill(html, '<!--docs-description-->', escapeAttr(page.description), 'docs.html')
  html = fill(html, '<!--docs-markdown-->', markdown, 'docs.html')
  html = fill(html, '<!--docs-og-title-->', escapeAttr(`${page.title} · VisualCI`), 'docs.html')
  html = fill(html, '<!--docs-og-description-->', escapeAttr(page.description), 'docs.html')
  html = fill(html, '<!--docs-url-->', `${SITE}/${page.slug}/`, 'docs.html')
  html = fill(html, '<!--docs-data-->', `<script id="docs-data" type="application/json">${json}</script>`, 'docs.html')
  await mkdir(join(dist, page.slug), { recursive: true })
  await writeFile(join(dist, page.slug, 'index.html'), html)
  const copy = [`# ${page.title}`, `> ${page.description}`, `Source: ${SITE}/${page.slug}/`, absoluteLinks(page.body)].join('\n\n') + '\n'
  await writeFile(join(dist, `${page.slug}.md`), copy)
}
console.log(`prerendered ${standalone.length} pages outside the docs (${standalone.map((p) => `/${p.slug}/`).join(', ')})`)

await rm(join(dist, 'docs.html'))
console.log(`prerendered ${pages.length} docs pages, with Markdown copies`)

// ---- llms.txt and llms-full.txt

const header = (await readFile(join(root, 'content/llms-header.md'), 'utf8')).trim()
const docsList = nav
  .map(
    (s) =>
      `### ${s.title}\n\n` +
      s.pages
        .map((p) => `- [${p.title}](${SITE}${docsMarkdownPath(p.slug)}): ${bySlug.get(p.slug).description}`)
        .join('\n'),
  )
  .join('\n\n')
const llms = `${header}

## Docs

Every docs page is also available as Markdown: add \`.md\` to its URL without the trailing slash (${SITE}/docs/agents/ is ${SITE}/docs/agents.md, and ${SITE}/docs/ is ${SITE}/docs/index.md), or request the page with \`Accept: text/markdown\`. The links below are the Markdown copies. All of it on one page: ${SITE}/llms-full.txt

${docsList}
`
await writeFile(join(dist, 'llms.txt'), llms)
const full = [header, ...pages.map(markdownCopy)].join('\n\n---\n\n')
await writeFile(join(dist, 'llms-full.txt'), `${full}\n`)
console.log(`wrote dist/llms.txt and dist/llms-full.txt (${full.length} characters)`)

await rm(join(root, 'dist-ssr'), { recursive: true, force: true })
