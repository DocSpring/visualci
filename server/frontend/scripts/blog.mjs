// The blog (content/blog), for scripts/prerender.mjs: content/blog/<slug>.md is the post at /blog/<slug>/, with its
// Markdown copy at /blog/<slug>.md, and the files in content/blog/<slug>/ (its images) served next to it. /blog/ lists
// the posts, newest first, and /blog/feed.xml is their Atom feed.
//
// Front matter: title, description, date (YYYY-MM-DD) and author, all required; `image`, a PNG or JPG in the post's
// folder for its link preview; `draft: true` keeps a post out of the build unless VISUALCI_BLOG_DRAFTS=1 (a dev server).
// A published post with a `[TODO` placeholder left in it fails the build.
// With no published posts there's no /blog/ at all, so the site never links an empty blog.
import { cp, readdir, readFile, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, root } from './docs-source.mjs'

export const blogDir = join(root, 'content/blog')

const SLUG = /^[a-z0-9]+(?:-[a-z0-9]+)*$/
/** Paths under /blog/ that can't be posts. */
const RESERVED = new Set(['feed', 'index'])

async function exists(path) {
  try {
    await stat(path)
    return true
  } catch {
    return false
  }
}

function parsePost(slug, source) {
  const file = `content/blog/${slug}.md`
  const match = source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/)
  if (!match) throw new Error(`${file} has no front matter`)
  const meta = {}
  for (const line of match[1].split('\n')) {
    const kv = line.match(/^(\w+):\s*(.*)$/)
    if (kv) meta[kv[1]] = kv[2].replace(/^"(.*)"$/, '$1')
  }
  for (const key of ['title', 'description', 'date', 'author']) {
    if (!meta[key]) throw new Error(`${file} has no ${key}`)
  }
  if (!/^\d{4}-\d{2}-\d{2}$/.test(meta.date) || Number.isNaN(Date.parse(`${meta.date}T00:00:00Z`))) {
    throw new Error(`${file}: date must be YYYY-MM-DD, not ${meta.date}`)
  }
  if (meta.image && !/\.(png|jpe?g)$/i.test(meta.image)) throw new Error(`${file}: image must be a PNG or JPG`)
  // A link or image by relative path (`chart.png`, `img/chart.png`) is a file in the post's folder.
  const body = match[2].trim().replace(/\]\((?![a-z][a-z0-9+.-]*:|\/|#)([^)\s]+)/gi, `](/blog/${slug}/$1`)
  return {
    slug,
    title: meta.title,
    description: meta.description,
    date: meta.date,
    author: meta.author,
    image: meta.image || null,
    draft: meta.draft === 'true',
    body,
  }
}

/** The published posts, newest first (and drafts too when `drafts`). Fails on a broken post, so it never ships. */
export async function loadPosts({ drafts = false } = {}) {
  if (!(await exists(blogDir))) return []
  const posts = []
  for (const entry of await readdir(blogDir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.md')) continue
    const slug = entry.name.slice(0, -'.md'.length)
    if (!SLUG.test(slug)) throw new Error(`content/blog/${entry.name}: a post's file name is its URL, in lowercase words and hyphens`)
    if (RESERVED.has(slug)) throw new Error(`content/blog/${entry.name}: /blog/${slug} is taken`)
    const post = parsePost(slug, await readFile(join(blogDir, entry.name), 'utf8'))
    if (post.image && !(await exists(join(blogDir, slug, post.image)))) {
      throw new Error(`content/blog/${slug}.md: image ${post.image} isn't in content/blog/${slug}/`)
    }
    // A post waiting on a fact (`[TODO ...]`) stays a draft: it never reaches the site with the placeholder in it.
    if (!post.draft && post.body.includes('[TODO')) throw new Error(`content/blog/${slug}.md still has a [TODO]: fill it in or keep the post a draft`)
    if (!post.draft || drafts) posts.push(post)
  }
  return posts.sort((a, b) => b.date.localeCompare(a.date) || a.slug.localeCompare(b.slug))
}

/** Copy each post's folder (its images) to /blog/<slug>/, next to its page. */
export async function copyPostFiles(posts, dist) {
  for (const post of posts) {
    const dir = join(blogDir, post.slug)
    if (await exists(dir)) await cp(dir, join(dist, 'blog', post.slug), { recursive: true })
  }
}

export const postPath = (post) => `/blog/${post.slug}/`
export const postMarkdown = (post) => `/blog/${post.slug}.md`
export const postImage = (post) => (post.image ? `${SITE}/blog/${post.slug}/${post.image}` : null)

const escapeHtml = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** "3 December 2026", from YYYY-MM-DD. */
export function formatDate(date) {
  return new Date(`${date}T00:00:00Z`).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' })
}

/** The line under a post's title: its date and author. */
export function postMetaHtml(post) {
  return `<p class="blog-meta"><time datetime="${post.date}">${formatDate(post.date)}</time> · ${escapeHtml(post.author)}${post.draft ? ' · <strong>Draft</strong>' : ''}</p>\n`
}

/** /blog/: every post, newest first. */
export function indexHtml(posts) {
  const items = posts.map(
    (p) =>
      `<li class="blog-item"><a class="blog-item-title" href="${postPath(p)}">${escapeHtml(p.title)}</a><p class="blog-meta"><time datetime="${p.date}">${formatDate(p.date)}</time> · ${escapeHtml(p.author)}</p><p class="blog-item-description">${escapeHtml(p.description)}</p></li>`,
  )
  return `<p>Notes from the people building VisualCI. Follow along with the <a href="/blog/feed.xml">Atom feed</a>.</p>\n<ul class="blog-list">${items.join('')}</ul>\n`
}

export function indexMarkdown(posts) {
  return [
    `Notes from the people building VisualCI. Atom feed: ${SITE}/blog/feed.xml`,
    posts.map((p) => `- [${p.title}](${SITE}${postMarkdown(p)}) (${p.date}, ${p.author}): ${p.description}`).join('\n'),
  ].join('\n\n')
}

/** The Atom feed, with each post's full HTML and absolute URLs (feed readers resolve nothing). */
export function atomFeed(posts, htmlBySlug) {
  const absolute = (html) => html.replace(/(href|src)="\/(?!\/)/g, `$1="${SITE}/`)
  const updated = `${posts[0].date}T00:00:00Z`
  const entries = posts.map(
    (p) => `  <entry>
    <title>${escapeHtml(p.title)}</title>
    <link rel="alternate" type="text/html" href="${SITE}${postPath(p)}"/>
    <id>${SITE}${postPath(p)}</id>
    <published>${p.date}T00:00:00Z</published>
    <updated>${p.date}T00:00:00Z</updated>
    <author><name>${escapeHtml(p.author)}</name></author>
    <summary>${escapeHtml(p.description)}</summary>
    <content type="html">${escapeHtml(absolute(htmlBySlug.get(p.slug)))}</content>
  </entry>`,
  )
  return `<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>VisualCI blog</title>
  <subtitle>Notes from the people building VisualCI.</subtitle>
  <link rel="self" type="application/atom+xml" href="${SITE}/blog/feed.xml"/>
  <link rel="alternate" type="text/html" href="${SITE}/blog/"/>
  <id>${SITE}/blog/</id>
  <updated>${updated}</updated>
${entries.join('\n')}
</feed>
`
}
