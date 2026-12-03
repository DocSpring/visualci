// After `pnpm build`: assembles dist-site, the static site Cloudflare serves at visualci.com (site/wrangler.jsonc),
// and checks it. The landing page becomes index.html; the docs, their Markdown copies, llms.txt, llms-full.txt,
// install.sh, favicons and the built assets come as they are; the app's index.html stays out (the app is
// app.visualci.com, served by the Rust server).
import { buildHosts } from './hosts.mjs'
import { createHash } from 'node:crypto'
import { cp, mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { join, relative } from 'node:path'
import { generateSkills } from './skills.mjs'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const dist = join(root, 'dist')
const out = join(root, 'dist-site')

await rm(out, { recursive: true, force: true })
await cp(dist, out, { recursive: true, filter: (src) => !['index.html', 'landing.html'].includes(relative(dist, src)) })
await cp(join(dist, 'landing.html'), join(out, 'index.html'))
await cp(join(root, 'site/_headers'), join(out, '_headers'))
// The commit the site was built from (GitHub Actions sets GITHUB_SHA): what's deployed, in one request.
await writeFile(join(out, 'version.txt'), `${process.env.GITHUB_SHA || 'dev'}\n`)
await writeFile(
  join(out, '404.html'),
  `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Not found · VisualCI</title><link rel="icon" href="/favicon.svg">
<body style="font-family: system-ui, sans-serif; max-width: 36rem; margin: 4rem auto; padding: 0 1rem; line-height: 1.5">
<h1 style="font-size: 1.25rem">There's nothing here.</h1>
<p>See <a href="/">VisualCI</a>, <a href="/docs/">the docs</a> or <a href="/llms.txt">llms.txt</a>.</p>
</body></html>
`,
)

// ---- Agent skills, for `npx skills add https://visualci.com`: each SKILL.md and the Agent Skills Discovery index
// (https://schemas.agentskills.io/discovery/0.2.0/schema.json) under /.well-known/agent-skills/.
const skills = await generateSkills()
const wellKnown = join(out, '.well-known/agent-skills')
const index = { $schema: 'https://schemas.agentskills.io/discovery/0.2.0/schema.json', skills: [] }
for (const [name, text] of skills) {
  await mkdir(join(wellKnown, name), { recursive: true })
  await writeFile(join(wellKnown, name, 'SKILL.md'), text)
  const description = JSON.parse(text.match(/^description: (.*)$/m)[1])
  const digest = `sha256:${createHash('sha256').update(text).digest('hex')}`
  index.skills.push({ name, type: 'skill-md', description, url: `/.well-known/agent-skills/${name}/SKILL.md`, digest })
}
await writeFile(join(wellKnown, 'index.json'), `${JSON.stringify(index, null, 2)}\n`)

// ---- checks: every docs page has its Markdown copy, and llms.txt links every one.
async function walk(dir) {
  const files = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) files.push(...(await walk(path)))
    else files.push(relative(out, path))
  }
  return files
}
const files = new Set(await walk(out))
// ---- sitemap.xml: every HTML page (not the 404 or the Markdown copies), and a robots.txt that names it. Cloudflare's
// managed robots.txt (content signals) is served ahead of ours.
const pageUrls = [...files]
  .filter((f) => f.endsWith('.html') && f !== '404.html')
  .map((f) => `https://visualci.com/${f === 'index.html' ? '' : f.slice(0, -'index.html'.length)}`)
  .sort()
await writeFile(
  join(out, 'sitemap.xml'),
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${pageUrls
    .map((u) => `  <url><loc>${u}</loc></url>`)
    .join('\n')}\n</urlset>\n`,
)
await writeFile(join(out, 'robots.txt'), 'User-agent: *\nAllow: /\n\nSitemap: https://visualci.com/sitemap.xml\n')
files.add('sitemap.xml')
files.add('robots.txt')
const problems = []
for (const required of ['index.html', '404.html', 'llms.txt', 'llms-full.txt', 'install.sh', 'install.md', 'ci.md', 'docs/index.html', 'docs/index.md']) {
  if (!files.has(required)) problems.push(`${required} is missing`)
}
if (files.has('landing.html')) problems.push('landing.html should only be index.html')
const llms = await readFile(join(out, 'llms.txt'), 'utf8')
for (const name of skills.keys()) {
  if (!llms.includes(`https://visualci.com/.well-known/agent-skills/${name}/SKILL.md`)) problems.push(`llms.txt doesn't list skill ${name}`)
}
const pages = [...files].filter((f) => f.startsWith('docs/') && f.endsWith('/index.html'))
for (const page of ['docs/index.html', ...pages]) {
  const slug = page === 'docs/index.html' ? 'index' : page.slice('docs/'.length, -'/index.html'.length)
  if (!files.has(`docs/${slug}.md`)) problems.push(`docs/${slug}/ has no docs/${slug}.md`)
  if (!llms.includes(`https://visualci.com/docs/${slug}.md`)) problems.push(`llms.txt doesn't link docs/${slug}.md`)
}
// /screenshots/ (VisualCI's own gallery, prerendered from its manifest) and its Markdown copy, linked from llms.txt.
if (!files.has('screenshots/index.html') || !files.has('screenshots.md')) problems.push('/screenshots/ or its Markdown copy is missing')
if (!llms.includes('https://visualci.com/screenshots.md')) problems.push("llms.txt doesn't link screenshots.md")

// The Compare two PDFs tool: its page and the WebAssembly it runs (scripts/wasm.mjs). Only the production build
// (VISUALCI_REQUIRE_WASM=1) must have the module; elsewhere it's built when Rust's wasm target is installed.
if (!files.has('tools/compare-pdfs/index.html')) problems.push('/tools/compare-pdfs/ is missing')
if (process.env.VISUALCI_REQUIRE_WASM === '1' && !files.has('visualci-pdf.wasm')) problems.push('visualci-pdf.wasm is missing')

// The comparisons (content/pages/compare): each page has its Markdown copy, linked from llms.txt.
const comparePages = [...files].filter((f) => f.startsWith('compare/') && f.endsWith('/index.html'))
if (!files.has('compare/index.html') || !files.has('compare/index.md')) problems.push('/compare/ or its Markdown copy is missing')
for (const page of comparePages) {
  const dir = page.slice(0, -'/index.html'.length)
  const slug = dir === 'compare' ? 'compare/index' : dir
  if (!files.has(`${slug}.md`)) problems.push(`${dir}/ has no ${slug}.md`)
  if (!llms.includes(`https://visualci.com/${slug}.md`)) problems.push(`llms.txt doesn't link ${slug}.md`)
}
// The blog (scripts/blog.mjs), once it has a post: /blog/ and each post with their Markdown copies, each post in
// llms.txt and in the Atom feed.
const blogPosts = [...files].filter((f) => f.startsWith('blog/') && f.endsWith('/index.html') && f !== 'blog/index.html')
if (blogPosts.length) {
  for (const required of ['blog/index.html', 'blog/index.md', 'blog/feed.xml']) {
    if (!files.has(required)) problems.push(`${required} is missing`)
  }
  const feed = files.has('blog/feed.xml') ? await readFile(join(out, 'blog/feed.xml'), 'utf8') : ''
  for (const page of blogPosts) {
    const slug = page.slice(0, -'/index.html'.length)
    if (!files.has(`${slug}.md`)) problems.push(`${slug}/ has no ${slug}.md`)
    if (!llms.includes(`https://visualci.com/${slug}.md`)) problems.push(`llms.txt doesn't link ${slug}.md`)
    if (!feed.includes(`<id>https://visualci.com/${slug}/</id>`)) problems.push(`blog/feed.xml has no entry for ${slug}/`)
  }
} else if (files.has('blog/index.html')) problems.push('/blog/ is built, but there are no posts')
for (const f of [...files].filter((f) => f.endsWith('.html') && f !== '404.html')) {
  if (!f.endsWith('index.html')) problems.push(`${f} isn't at a directory URL, so the sitemap can't list it`)
}
if (pageUrls.length < 40) problems.push(`sitemap.xml lists only ${pageUrls.length} pages`)
const landing = await readFile(join(out, 'index.html'), 'utf8')
// To the app the site was built for (scripts/hosts.mjs: visualci.com's, unless VISUALCI_*_URL name others)
const appHost = buildHosts(process.env).app
if (!landing.includes(`${appHost}/auth/github`)) problems.push(`the landing page's sign-in doesn't go to ${appHost}`)
// The CLI version the docs pin (VISUALCI_VERSION=x.y.z) must be a published release, so install.sh never 404s: a
// release goes out after CI on main passes (.github/workflows/release.yml), later than this site deploys. Pin the newest
// release once it's out; the pin can't be newer than the workspace version (Cargo.toml).
const cargo = await readFile(join(root, '../../Cargo.toml'), 'utf8')
const cliVersion = cargo.match(/^version = "(.*)"/m)[1]
const newer = (a, b) => {
  const [x, y] = [a, b].map((v) => v.split('.').map(Number))
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i]
  return false
}
const pins = new Set()
for (const page of [...files].filter((f) => f.endsWith('.md'))) {
  const text = await readFile(join(out, page), 'utf8')
  for (const m of text.matchAll(/VISUALCI_VERSION=v?([0-9][0-9.]*[0-9])/g)) pins.add(`${page} ${m[1]}`)
  // VisualCI's GitHub Action, pinned to a release tag of this repository.
  for (const m of text.matchAll(/DocSpring\/visualci\/clients\/github-action@v([0-9][0-9.]*[0-9])/g)) pins.add(`${page} ${m[1]}`)
}
const released = new Map()
for (const pin of pins) {
  const [page, version] = pin.split(' ')
  if (newer(version, cliVersion)) problems.push(`${page} pins VISUALCI_VERSION=${version}, newer than the CLI (${cliVersion})`)
  if (!released.has(version)) {
    const headers = process.env.GITHUB_TOKEN ? { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {}
    const response = await fetch(`https://api.github.com/repos/DocSpring/visualci/releases/tags/v${version}`, { headers })
    released.set(version, response.status === 200 ? true : response.status === 404 ? false : null)
    if (released.get(version) === null) console.warn(`couldn't check release v${version}: HTTP ${response.status}`)
  }
  if (released.get(version) === false) problems.push(`${page} pins VISUALCI_VERSION=${version}, which isn't released`)
}
// One version everywhere: the app's add-to-CI step shows these snippets, so a page left behind shows an old release.
const versions = new Set([...pins].map((p) => p.split(' ')[1]))
if (versions.size > 1) problems.push(`the docs pin more than one CLI release (${[...versions].join(', ')}): pin the newest everywhere`)
{
  const headers = process.env.GITHUB_TOKEN ? { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {}
  const response = await fetch('https://api.github.com/repos/DocSpring/visualci/releases/latest', { headers })
  const latest = response.status === 200 ? (await response.json()).tag_name?.replace(/^v/, '') : null
  for (const version of versions) {
    if (latest && newer(latest, version)) console.warn(`the docs pin ${version}; ${latest} is out: move the pins to it`)
  }
}
// Production builds (VISUALCI_ANALYTICS=1, analytics.ts) carry the marketing site's Plausible script on every page but
// the plain 404, and never the app's.
if (process.env.VISUALCI_ANALYTICS === '1') {
  for (const page of [...files].filter((f) => f.endsWith('.html') && f !== '404.html')) {
    const html = await readFile(join(out, page), 'utf8')
    if (!html.includes('pa-Oue-ZcBkMZOgGWyf-RjLi.js')) problems.push(`${page} has no Plausible script`)
    if (html.includes('pa-wNL8dLjkbU9hzu_qzvaIT.js')) problems.push(`${page} has the app's Plausible script`)
  }
}
if (problems.length) {
  console.error(`dist-site: ${problems.length} problems:\n- ${problems.join('\n- ')}`)
  process.exit(1)
}
console.log(`dist-site: ${files.size} files, ${pages.length + 1} docs pages, each with its Markdown copy in llms.txt`)
