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
// ---- /screenshots/: VisualCI's own public gallery (visualci.yml's `gallery`), from its manifest at build time, so the
// page works without JavaScript and for agents. If the app can't be reached, the page says so and links the manifest:
// a site deploy never waits on the app.
const GALLERY_MANIFEST = 'https://app.visualci.com/g/docspring/visualci.json'

async function galleryManifest() {
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      const res = await fetch(GALLERY_MANIFEST, { signal: AbortSignal.timeout(15000) })
      if (res.ok) return await res.json()
      console.warn(`screenshots: ${GALLERY_MANIFEST} gave HTTP ${res.status}`)
    } catch (e) {
      console.warn(`screenshots: ${GALLERY_MANIFEST}: ${e.message}`)
    }
  }
  return null
}

const escapeHtml = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** `screenshots/app/billing/free/1440-dark-2x` → the screen `app/billing/free`, desktop, dark, 2x. A name that isn't
 * `<width>-<theme>` is its own screen, shown as it is. */
function parseShot(name) {
  const parts = name.split('/')
  const last = parts.pop()
  const m = /^(\d+)-(light|dark)(-2x)?$/.exec(last)
  const screen = parts.filter((p, i) => !(i === 0 && p === 'screenshots')).join('/')
  if (!m) return { screen: parts.length ? `${screen}/${last}` : last, device: 'desktop', theme: 'light', x2: false }
  return { screen, device: Number(m[1]) >= 768 ? 'desktop' : 'phone', theme: m[2], x2: !!m[3] }
}

/** The page's sections, each a list of screens with their versions ({device, theme, url, url2x, width, height}).
 * Screens under `app/` are the web app (on desktop and phone, whichever groups they came from); the rest are the
 * site. */
function gallerySections(manifest) {
  const sections = new Map()
  for (const group of manifest.groups) {
    for (const item of group.items) {
      const shot = parseShot(item.name)
      const key = shot.screen.startsWith('app/') ? 'app' : 'site'
      if (!sections.has(key)) {
        const title = key === 'app' ? 'The web app' : 'visualci.com and its docs'
        sections.set(key, { key, title, screens: new Map() })
      }
      const screens = sections.get(key).screens
      if (!screens.has(shot.screen)) screens.set(shot.screen, new Map())
      const versions = screens.get(shot.screen)
      const vkey = `${shot.device}-${shot.theme}`
      const v = versions.get(vkey) ?? { device: shot.device, theme: shot.theme }
      if (shot.x2) v.url2x = item.url
      else Object.assign(v, { url: item.url, width: item.width, height: item.height })
      versions.set(vkey, v)
    }
  }
  const order = ['app', 'site']
  return [...sections.values()]
    .sort((a, b) => order.indexOf(a.key) - order.indexOf(b.key))
    .map((s) => ({
      ...s,
      screens: [...s.screens]
        .map(([screen, versions]) => ({ screen, versions: [...versions.values()].filter((v) => v.url) }))
        .filter((s) => s.versions.length)
        .sort((a, b) => screenOrder(a.screen) - screenOrder(b.screen) || a.screen.localeCompare(b.screen)),
    }))
}

/** The homepage first, then the docs home, then the rest by name. */
const screenOrder = (screen) => (screen === 'landing' ? 0 : screen === 'docs/index' ? 1 : 2)

/** `app/billing/free` → "Billing, free"; `docs/ci/github-actions` → "Docs: CI, GitHub Actions"; `landing` →
 * "Homepage". */
function screenTitle(screen) {
  const words = { ci: 'CI', api: 'API', cli: 'CLI', pdf: 'PDF', json: 'JSON', html: 'HTML', github: 'GitHub', gitlab: 'GitLab', circleci: 'CircleCI', rspec: 'RSpec', vitest: 'Vitest', jest: 'Jest', insta: 'insta', syrupy: 'syrupy', buildkite: 'Buildkite' }
  const word = (w) => w.split('-').map((p) => words[p] ?? p).join(' ')
  const cap = (t) => t.charAt(0).toUpperCase() + t.slice(1)
  if (screen === 'landing') return 'Homepage'
  if (screen === 'docs/index') return 'Docs home'
  const parts = screen.split('/')
  if (parts[0] === 'docs') return `Docs: ${parts.slice(1).map((p) => cap(word(p))).join(', ')}`
  if (parts[0] === 'app') parts.shift()
  return cap(parts.map(word).join(', '))
}

/** The version a card shows for a theme and device: exactly that, else the same device, else the same theme, else any. */
function pickVersion(versions, device, theme) {
  return (
    versions.find((v) => v.device === device && v.theme === theme) ??
    versions.find((v) => v.device === device) ??
    versions.find((v) => v.theme === theme) ??
    versions[0]
  )
}

function galleryHtml(manifest) {
  const intro = `<p class="gx-lede">Every screen of VisualCI's web app, light and dark, on a desktop and on a phone. VisualCI's own tests take them, and they come from its <a href="/docs/gallery/">public gallery</a>, so each one changes when it is approved. As JSON: <a href="${GALLERY_MANIFEST}">visualci.json</a>.</p>`
  if (!manifest?.groups?.length) {
    return `${intro}<div id="screenshot-gallery" class="gx"><p class="muted">The screenshots couldn't be loaded when this page was built.</p></div>`
  }
  const sections = gallerySections(manifest).map((section) => {
    const cards = section.screens.map(({ screen, versions }) => {
      const shown = pickVersion(versions, 'desktop', 'light')
      const title = screenTitle(screen)
      const data = escapeHtml(JSON.stringify(versions))
      return `<a class="gx-card" href="${escapeHtml(shown.url)}" data-title="${escapeHtml(title)}" data-versions="${data}"><span class="gx-thumb" data-device="${shown.device}"><img src="${escapeHtml(shown.url)}" width="${shown.width}" height="${shown.height}" alt="${escapeHtml(title)}" loading="lazy" decoding="async"></span><span class="gx-name">${escapeHtml(title)}</span></a>`
    })
    return `<section class="gx-section" data-section="${section.key}"><div class="gx-section-head"><h2>${escapeHtml(section.title)}</h2><span class="gx-count">${section.screens.length} screens</span></div><div class="gx-grid" data-device="desktop">${cards.join('')}</div></section>`
  })
  return `${intro}<div id="screenshot-gallery" class="gx">${sections.join('')}</div>`
}

function galleryMarkdown(manifest) {
  const head = `VisualCI's own screenshots of its web app, light and dark, on a desktop and on a phone, as approved on main, from its public gallery (${SITE}/docs/gallery.md). Each has a 2x copy for high-density screens (the same URL ending in -2x.png). The manifest: ${GALLERY_MANIFEST}`
  if (!manifest?.groups?.length) return `${head}\n\nThe screenshots couldn't be loaded when this page was built.`
  const sections = gallerySections(manifest).map(
    (s) =>
      `## ${s.title}\n\n` +
      s.screens
        .map(({ screen, versions }) => `- ${screenTitle(screen)}: ${versions.map((v) => `[${v.device}, ${v.theme}](${v.url})`).join(', ')}`)
        .join('\n'),
  )
  return [head, ...sections].join('\n\n')
}

const manifest = await galleryManifest()
await writeStandalone({
  slug: 'screenshots',
  title: 'Screenshots',
  description: "Every screen of VisualCI's web app, light and dark, on a desktop and on a phone, from its own public gallery.",
  html: galleryHtml(manifest),
  copy: galleryMarkdown(manifest),
})
const shotCount = manifest?.groups?.reduce((n, g) => n + g.items.length, 0) ?? 0
console.log(`prerendered /screenshots/ (${shotCount} screenshots${manifest ? '' : ': the manifest could not be loaded'})`)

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
