// After `vite build` (the browser bundles) and `vite build --ssr` (the renderers, in dist-ssr):
//
// - puts the landing page's server-rendered HTML into dist/landing.html;
// - renders every docs page (content/docs/**/*.md, in the order of src/docs/nav.ts) to dist/docs/<slug>/index.html,
//   and writes its Markdown copy to dist/docs/<slug>.md, for agents;
// - writes dist/llms.txt (content/llms-header.md, then every docs page) and dist/llms-full.txt (every page in full).
//
// Fails on anything missing (a placeholder, a page's title or description, a sidebar entry without a file), so a broken
// build never ships a blank page.
import { buildModel as galleryBuildModel, load as galleryLoad, render as galleryRender } from 'visualci-gallery/render'
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { Marked } from 'marked'
import { fillCliVersion, latestCliSha256, latestCliVersion } from './cli-version.mjs'
import { SITE, absoluteLinks, pageSlugs, parsePage, readPage as readSource, root } from './docs-source.mjs'

// Every page with the CLI release filled in (scripts/cli-version.mjs).
const cliVersion = await latestCliVersion()
const cliSha256 = await latestCliSha256()
const readPage = async (slug) => {
  const page = await readSource(slug)
  return { ...page, body: fillCliVersion(page.body, cliVersion, cliSha256) }
}
console.log(`the docs install CLI ${cliVersion} (Linux x86_64 SHA-256 ${cliSha256})`)
import { buildHosts, hostsMeta } from './hosts.mjs'
import { changelogFeed, changelogHtml, changelogMarkdown, loadChangelog } from './changelog.mjs'
import { atomFeed, blogDir, copyPostFiles, indexHtml, indexMarkdown, loadPosts, postJsonLd, postMarkdown, postMetaHtml, postOgLine, postPath } from './blog.mjs'
import { ogPng } from './og.mjs'

const dist = join(root, 'dist')

/** Draw a page's link-preview card (scripts/og.mjs) to dist/og/<path>.png and return its URL, for og:image. */
async function writeOg(path, card) {
  const file = join(dist, 'og', `${path}.png`)
  await mkdir(dirname(file), { recursive: true })
  await writeFile(file, await ogPng(card))
  return `${SITE}/og/${path}.png`
}
const SITE_OG = 'https://visualci.com/og.png'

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

const slugs = docsSections.flatMap((s) => s.slugs)
const files = await pageSlugs()
for (const slug of slugs) {
  if (!files.includes(slug)) throw new Error(`src/docs/nav.ts lists ${slug}, but content/docs/${slug}.md is missing`)
}
for (const file of files) {
  if (!slugs.includes(file)) throw new Error(`content/docs/${file}.md isn't in the sidebar (src/docs/nav.ts)`)
}
const pages = await Promise.all(
  slugs.map((slug) => readPage(slug)),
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
    .replace(/&(?:[a-z]+|#\d+|#x[0-9a-f]+);/g, '') // entities, named or numeric: "what&#39;s" is "whats"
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
  html = fill(html, SITE_OG, await writeOg(`docs/${page.slug}`, { section: 'Docs', title: page.title, line: page.description }), 'docs.html')
  const htmlFile = page.slug === 'index' ? join(dist, 'docs/index.html') : join(dist, 'docs', page.slug, 'index.html')
  await mkdir(dirname(htmlFile), { recursive: true })
  await writeFile(htmlFile, html)
  const mdFile = join(dist, 'docs', `${page.slug}.md`)
  await mkdir(dirname(mdFile), { recursive: true })
  await writeFile(mdFile, markdownCopy(page))
}
// ---- Pages outside the docs (content/pages: the privacy policy, the terms, the comparisons under compare/): the docs'
// design without the sidebar. content/pages/<path>.md is /<path>/ with a Markdown copy at /<path>.md, and
// content/pages/<dir>/index.md is /<dir>/ with its copy at /<dir>/index.md. They're not in the sidebar or llms.txt's
// docs list; the comparisons get their own section in llms.txt.
const standalonePath = (slug) => (slug.endsWith('index') ? `/${slug.slice(0, -'index'.length)}` : `/${slug}/`)
const standaloneMarkdown = (slug) => `/${slug}.md`
async function standaloneSlugs(dir, prefix = '') {
  const out = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) out.push(...(await standaloneSlugs(join(dir, entry.name), `${prefix}${entry.name}/`)))
    else if (entry.name.endsWith('.md')) out.push(`${prefix}${entry.name.replace(/\.md$/, '')}`)
  }
  return out.sort()
}
const standalone = []
for (const slug of await standaloneSlugs(join(root, 'content/pages'))) {
  standalone.push(parsePage(slug, await readFile(join(root, 'content/pages', `${slug}.md`), 'utf8')))
}
/** Write a page outside the docs: /<path>/index.html in the docs' design, its Markdown copy and its link-preview card
 * (dist/og/<slug>.png: `og` sets the card's section word, the line under its title, by default the description, and
 * its image). `head` is added to the page's <head> (the blog's feed link). */
async function writeStandalone({ slug, title, description, html: body, copy, og = {}, head = '', meta }) {
  const markdown = standaloneMarkdown(slug)
  const path = standalonePath(slug)
  const data = { slug, title, description, html: body, nav: [], markdown, ...(meta ? { meta } : {}) }
  const json = JSON.stringify(data).replace(/</g, '\\u003c')
  let html = template
  html = fill(html, '<!--docs-->', renderDoc(data), 'docs.html')
  html = fill(html, '<!--docs-title-->', escapeAttr(`${title} · VisualCI`), 'docs.html')
  html = fill(html, '<!--docs-description-->', escapeAttr(description), 'docs.html')
  html = fill(html, '<!--docs-markdown-->', markdown, 'docs.html')
  html = fill(html, '<!--docs-og-title-->', escapeAttr(`${title} · VisualCI`), 'docs.html')
  html = fill(html, '<!--docs-og-description-->', escapeAttr(description), 'docs.html')
  html = fill(html, '<!--docs-url-->', `${SITE}${path}`, 'docs.html')
  html = fill(html, '<!--docs-data-->', `<script id="docs-data" type="application/json">${json}</script>`, 'docs.html')
  html = fill(html, SITE_OG, await writeOg(slug, { title, line: description, ...og }), 'docs.html')
  if (head) html = fill(html, '</head>', `${head}\n  </head>`, 'docs.html')
  await mkdir(join(dist, path), { recursive: true })
  await writeFile(join(dist, path, 'index.html'), html)
  await mkdir(dirname(join(dist, markdown)), { recursive: true })
  await writeFile(join(dist, markdown), [`# ${title}`, `> ${description}`, `Source: ${SITE}${path}`, copy].join('\n\n') + '\n')
}
for (const page of standalone) {
  await writeStandalone({
    slug: page.slug,
    title: page.title,
    description: page.description,
    html: await marked.parse(page.body),
    copy: absoluteLinks(page.body),
  })
}
// ---- /screenshots/: VisualCI's own public gallery (visualci.yml's `gallery`), rendered at build time by the shared
// gallery library (visualci-gallery, clients/gallery), so the page works without JavaScript and for agents; the
// browser hydrates the same markup (src/docs-client.tsx). The build fails when the manifest can't be read, so the page
// never ships without its screenshots.
const GALLERY_MANIFEST = 'https://app.visualci.com/g/docspring/visualci.json'

/** `screenshots/app/billing/free` → "Billing, free"; `screenshots/app/dashboard` → "Dashboard". */
function screenTitle(key) {
  const words = { ci: 'CI', api: 'API', cli: 'CLI', pdf: 'PDF', json: 'JSON', html: 'HTML', github: 'GitHub', gitlab: 'GitLab', circleci: 'CircleCI', rspec: 'RSpec', vitest: 'Vitest', jest: 'Jest', insta: 'insta', syrupy: 'syrupy', buildkite: 'Buildkite' }
  const word = (w) => w.split('-').map((p) => words[p] ?? p).join(' ')
  const parts = key.split('/').filter((p, i) => !(i === 0 && p === 'screenshots'))
  if (parts[0] === 'app') parts.shift()
  const title = parts.map(word).join(', ')
  return title.charAt(0).toUpperCase() + title.slice(1)
}

/** The web app's desktop and phone shots come in two manifest groups (App at 1440, Phone at 390); the page shows each
 * screen once, with both sizes, so they're read as one group. Other groups (the site's own pages, published for its
 * figures) aren't shown here. */
const GALLERY_GROUPS = ['App', 'Phone']
let galleryManifest = null
const galleryFetch = async (url, init) => {
  const res = await fetch(url, init)
  if (!res.ok) return res
  const manifest = await res.json()
  galleryManifest = { ...manifest, groups: [{ name: 'App', title: 'The web app', items: manifest.groups.filter((g) => GALLERY_GROUPS.includes(g.name)).flatMap((g) => g.items) }] }
  return new Response(JSON.stringify(galleryManifest))
}
// load() retries, then fails the build naming the URL; the screens it finds give the titles and the order.
const galleryKeys = (await galleryLoad({ manifest: GALLERY_MANIFEST, fetch: galleryFetch })).groups.flatMap((g) => g.screens.map((sc) => sc.key))
const gallery = galleryBuildModel(galleryManifest, {
  title: null,
  credit: false,
  newBadges: false,
  screens: Object.fromEntries(galleryKeys.map((key) => [key, { title: screenTitle(key) }])),
  order: [...galleryKeys].sort((a, b) => screenTitle(a).localeCompare(screenTitle(b))),
})
const galleryShots = galleryManifest.groups.reduce((n, g) => n + g.items.length, 0)

/** Desktop before phone, then light before dark, as the gallery's switches list them. */
const variantsBySize = (variants) => {
  const rank = (v) => ['desktop', 'phone'].indexOf(v.values.size) * 2 + ['light', 'dark'].indexOf(v.values.theme)
  return [...variants].sort((a, b) => rank(a) - rank(b))
}

function galleryMarkdown() {
  const head = `VisualCI's own screenshots of its web app, light and dark, on a desktop and on a phone, as approved on main, from its public gallery (${SITE}/docs/gallery.md). Each has a 2x copy for high-density screens (the same URL ending in -2x.png). The manifest: ${GALLERY_MANIFEST}`
  const sections = gallery.groups.map(
    (g) => `## ${g.title}\n\n` + g.screens.map((sc) => `- ${sc.title}: ${variantsBySize(sc.variants).map((v) => `[${v.values.size}, ${v.values.theme}](${v.url})`).join(', ')}`).join('\n'),
  )
  return [head, ...sections].join('\n\n')
}

await writeStandalone({
  slug: 'screenshots',
  title: 'Screenshots',
  description: "Every screen of VisualCI's web app, light and dark, on a desktop and on a phone, from its own public gallery.",
  html:
    `<p class="gx-lede">Every screen of VisualCI's web app, light and dark, on a desktop and on a phone. This page is a VisualCI gallery: VisualCI's own tests take the screenshots, and each one changes here when its change is approved. <a href="/docs/gallery/">Publish a gallery of your own</a>, or read this one as JSON: <a href="${GALLERY_MANIFEST}">visualci.json</a>.</p>` +
    `<div id="screenshot-gallery" class="gx">${galleryRender(gallery)}</div>`,
  copy: galleryMarkdown(),
})
console.log(`prerendered /screenshots/ (${galleryShots} screenshots, ${galleryKeys.length} screens)`)

// The /compare/ index first, then the pages in alphabetical order.
const comparisons = standalone
  .filter((p) => p.slug.startsWith('compare/'))
  .sort((a, b) => (a.slug === 'compare/index' ? -1 : b.slug === 'compare/index' ? 1 : a.slug.localeCompare(b.slug)))
if (!comparisons.some((p) => p.slug === 'compare/index')) throw new Error('content/pages/compare/index.md is missing')
console.log(`prerendered ${standalone.length} pages outside the docs (${standalone.map((p) => standalonePath(p.slug)).join(', ')})`)

// ---- The blog (scripts/blog.mjs): /blog/, a page per post and /blog/feed.xml, only once there's a published post.
const posts = await loadPosts({ drafts: process.env.VISUALCI_BLOG_DRAFTS === '1' })
if (posts.length) {
  const feedLink = '<link rel="alternate" type="application/atom+xml" title="VisualCI blog" href="/blog/feed.xml" />'
  const postHtml = new Map()
  for (const post of posts) {
    const body = await marked.parse(post.body)
    postHtml.set(post.slug, body)
    await writeStandalone({
      slug: `blog/${post.slug}`,
      title: post.title,
      description: post.description,
      html: body,
      meta: postMetaHtml(post),
      copy: `${post.day}, ${post.author}\n\n${absoluteLinks(post.body)}`,
      og: { section: 'Blog', line: postOgLine(post), image: post.image ? join(blogDir, post.slug, post.image) : null },
      head: `${feedLink}\n    ${postJsonLd(post)}`,
    })
  }
  await writeStandalone({
    slug: 'blog/index',
    title: 'Blog',
    description: 'Notes from the people building VisualCI.',
    html: indexHtml(posts),
    copy: indexMarkdown(posts),
    head: feedLink,
  })
  await copyPostFiles(posts, dist)
  await writeFile(join(dist, 'blog/feed.xml'), atomFeed(posts, postHtml))
  console.log(`prerendered the blog: ${posts.map(postPath).join(', ')}, /blog/ and /blog/feed.xml`)
}

// ---- The changelog (scripts/changelog.mjs): /changelog/, its Markdown copy and /changelog/feed.xml.
const changelog = await loadChangelog()
{
  const render = (md) => marked.parse(md)
  await writeStandalone({
    slug: 'changelog',
    title: changelog.title,
    description: changelog.description,
    html: await changelogHtml(changelog, render),
    copy: absoluteLinks(changelogMarkdown(changelog)),
    head: '<link rel="alternate" type="application/atom+xml" title="VisualCI changelog" href="/changelog/feed.xml" />',
  })
  await writeFile(join(dist, 'changelog/feed.xml'), await changelogFeed(changelog, render))
  console.log(`prerendered /changelog/ (${changelog.days.length} days) and /changelog/feed.xml`)
}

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
const skillsList = pages
  .filter((p) => p.skill)
  .map((p) => `- [${p.skill.name}](${SITE}/.well-known/agent-skills/${p.skill.name}/SKILL.md): ${p.title}`)
  .join('\n')
const llms = `${header}

## Docs

Every docs page is also available as Markdown: add \`.md\` to its URL without the trailing slash (${SITE}/docs/agents/ is ${SITE}/docs/agents.md, and ${SITE}/docs/ is ${SITE}/docs/index.md), or request the page with \`Accept: text/markdown\`. The links below are the Markdown copies. All of it on one page: ${SITE}/llms-full.txt

${docsList}

## Comparisons

How VisualCI compares with other visual and snapshot testing tools, each with a feature table, prices and sources. Markdown copies:

${comparisons.map((p) => `- [${p.title}](${SITE}${standaloneMarkdown(p.slug)}): ${p.description}`).join('\n')}

${
  posts.length
    ? `## Blog

Notes from the people building VisualCI, newest first. Markdown copies (all of them: ${SITE}/blog/index.md; Atom feed: ${SITE}/blog/feed.xml):

${posts.map((p) => `- [${p.title}](${SITE}${postMarkdown(p)}) (${p.day}): ${p.description}`).join('\n')}

`
    : ''
}## Changelog

What changed for people using VisualCI, newest first: [${SITE}/changelog.md](${SITE}/changelog.md) (Atom feed: ${SITE}/changelog/feed.xml)

## Screenshots

VisualCI's web app and site, from its own public gallery: [${SITE}/screenshots.md](${SITE}/screenshots.md)

## Agent skills

Each is one of the docs pages above, for coding agents. \`npx skills add ${SITE}\` installs them all, and ${SITE}/docs/skills.md covers the plugin. Each skill's SKILL.md:

${skillsList}
`
await writeFile(join(dist, 'llms.txt'), llms)
const full = [header, ...pages.map(markdownCopy)].join('\n\n---\n\n')
await writeFile(join(dist, 'llms-full.txt'), `${full}\n`)
console.log(`wrote dist/llms.txt and dist/llms-full.txt (${full.length} characters)`)

// ---- Hosts: every site page carries the hosts it links to, as the app's page gets them from the server, so the
// browser reads the same meta tags on both (src/lib/hosts.ts). The app's page (index.html) is left alone.

{
  const meta = hostsMeta(buildHosts(process.env))
  let count = 0
  for (const entry of await readdir(dist, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.html')) continue
    const file = join(entry.parentPath, entry.name)
    if (file === join(dist, 'index.html')) continue
    const html = await readFile(file, 'utf8')
    const charset = html.match(/<meta charset="[^"]*"\s*\/?>/i)
    if (!charset) throw new Error(`${file} has no <meta charset>, so the hosts can't follow it`)
    await writeFile(file, html.replace(charset[0], `${charset[0]}${meta}`))
    count++
  }
  console.log(`wrote the hosts into ${count} site pages`)
}

// public/'s Markdown and text files for agents (ci.md and the rest) are copied as they are: fill in the CLI release there too.
async function publicTextFiles(dir, base = dir) {
  const out = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...(await publicTextFiles(path, base)))
    else if (/\.(md|txt)$/.test(entry.name)) out.push(path.slice(base.length + 1))
  }
  return out
}
for (const file of await publicTextFiles(join(root, 'public'))) {
  const text = await readFile(join(dist, file), 'utf8')
  if (text.search(/\{\{cli_(version|sha256)\}\}/) >= 0) await writeFile(join(dist, file), fillCliVersion(text, cliVersion, cliSha256))
}

await rm(join(root, 'dist-ssr'), { recursive: true, force: true })
