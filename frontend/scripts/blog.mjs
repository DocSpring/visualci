// The blog (content/blog), for scripts/prerender.mjs: content/blog/<slug>.md is the post at /blog/<slug>/, with its
// Markdown copy at /blog/<slug>.md, and the files in content/blog/<slug>/ (its images) served next to it. /blog/ lists
// the posts, newest first, and /blog/feed.xml is their Atom feed.
//
// Front matter: title, description, date and author, all required. `date` is when the post was published, with its
// time and timezone (2026-12-04T18:18:16+13:00): posts are sorted by it, and the page shows its date as written; `image`, a PNG or JPG in the post's
// folder, shown cropped on its link-preview card (scripts/og.mjs draws one for every post, with or without it); `draft: true` keeps a post out of the build unless VISUALCI_BLOG_DRAFTS=1 (a dev server).
// A published post with a `[TODO` placeholder left in it fails the build.
// With no published posts there's no /blog/ at all, so the site never links an empty blog.
import { cp, readdir, readFile, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, root } from './docs-source.mjs'

export const blogDir = join(root, 'content/blog')

/** A publish time: date, time and a timezone (Z or an offset). */
const DATETIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?(?:Z|[+-]\d{2}:\d{2})$/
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

export function parsePost(slug, source) {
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
  // Two posts on one day are ordered by their times, so a date alone isn't enough.
  if (!DATETIME.test(meta.date) || Number.isNaN(Date.parse(meta.date))) {
    throw new Error(`${file}: date must be when the post was published, with its time and timezone (2026-12-04T18:18:16+13:00), not ${meta.date}`)
  }
  if (meta.image && !/\.(png|jpe?g)$/i.test(meta.image)) throw new Error(`${file}: image must be a PNG or JPG`)
  // A link or image by relative path (`chart.png`, `img/chart.png`) is a file in the post's folder.
  const body = match[2].trim().replace(/\]\((?![a-z][a-z0-9+.-]*:|\/|#)([^)\s]+)/gi, `](/blog/${slug}/$1`)
  return {
    slug,
    title: meta.title,
    description: meta.description,
    /** The publish time as written, with its timezone. */
    date: meta.date,
    /** The day it was published, in the timezone it was written in: what the page shows. */
    day: meta.date.slice(0, 10),
    time: Date.parse(meta.date),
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
  return sortPosts(posts)
}

/** Newest first by publish time; posts published at the same moment by slug, so the order never depends on the file system. */
export function sortPosts(posts) {
  return posts.sort((a, b) => b.time - a.time || a.slug.localeCompare(b.slug))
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
/** The post's link-preview card (scripts/og.mjs), made at build time from its title, date, author and image. */
export const postOgImage = (post) => `${SITE}/og/blog/${post.slug}.png`
/** The line under the title on the post's card. */
export const postOgLine = (post) => `${formatDate(post.day)} · ${post.author}`

const escapeHtml = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** "3 December 2026", from YYYY-MM-DD. */
export function formatDate(day) {
  return new Date(`${day}T00:00:00Z`).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' })
}

const dateHtml = (post) => `<time datetime="${post.date}">${formatDate(post.day)}</time>`

/** The line under a post's title, beside View as Markdown and Copy page: its date and author (inner HTML). */
export function postMetaHtml(post) {
  return `${dateHtml(post)} · ${escapeHtml(post.author)}${post.draft ? ' · <strong>Draft</strong>' : ''}`
}

/** The post's schema.org BlogPosting, for its page's <head>. */
export function postJsonLd(post) {
  const data = {
    '@context': 'https://schema.org',
    '@type': 'BlogPosting',
    headline: post.title,
    description: post.description,
    datePublished: post.date,
    author: { '@type': 'Person', name: post.author },
    publisher: { '@type': 'Organization', name: 'VisualCI', url: SITE },
    url: `${SITE}${postPath(post)}`,
    mainEntityOfPage: `${SITE}${postPath(post)}`,
    image: [postOgImage(post), ...(post.image ? [postImage(post)] : [])],
  }
  return `<script type="application/ld+json">${JSON.stringify(data).replace(/</g, '\\u003c')}</script>`
}

/** /blog/: every post, newest first. */
export function indexHtml(posts) {
  const items = posts.map(
    (p) =>
      `<li class="blog-item"><a class="blog-item-title" href="${postPath(p)}">${escapeHtml(p.title)}</a><p class="blog-meta">${dateHtml(p)} · ${escapeHtml(p.author)}</p><p class="blog-item-description">${escapeHtml(p.description)}</p></li>`,
  )
  return `<p>Notes from the people building VisualCI. Follow along with the <a href="/blog/feed.xml">Atom feed</a>.</p>\n<ul class="blog-list">${items.join('')}</ul>\n`
}

export function indexMarkdown(posts) {
  return [
    `Notes from the people building VisualCI. Atom feed: ${SITE}/blog/feed.xml`,
    posts.map((p) => `- [${p.title}](${SITE}${postMarkdown(p)}) (${p.day}, ${p.author}): ${p.description}`).join('\n'),
  ].join('\n\n')
}

/** The Atom feed, with each post's full HTML and absolute URLs (feed readers resolve nothing). */
export function atomFeed(posts, htmlBySlug) {
  const absolute = (html) => html.replace(/(href|src)="\/(?!\/)/g, `$1="${SITE}/`)
  const updated = posts[0].date
  const entries = posts.map(
    (p) => `  <entry>
    <title>${escapeHtml(p.title)}</title>
    <link rel="alternate" type="text/html" href="${SITE}${postPath(p)}"/>
    <id>${SITE}${postPath(p)}</id>
    <published>${p.date}</published>
    <updated>${p.date}</updated>
    <author><name>${escapeHtml(p.author)}</name></author>
    <summary>${escapeHtml(p.description)}</summary>
    <media:thumbnail url="${postOgImage(p)}" width="1200" height="630"/>
    <content type="html">${escapeHtml(absolute(htmlBySlug.get(p.slug)))}</content>
  </entry>`,
  )
  return `<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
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
