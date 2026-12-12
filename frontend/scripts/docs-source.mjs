// The docs pages' Markdown source (content/docs), shared by scripts/prerender.mjs (the site) and scripts/skills.mjs
// (the agent skills generated from the pages).
import { readdir, readFile } from 'node:fs/promises'
import { fillPricing } from './pricing.mjs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

export const SITE = 'https://visualci.com'
export const root = fileURLToPath(new URL('..', import.meta.url))
export const contentDir = join(root, 'content/docs')

/** A page's Markdown copy: /docs/index.md for the index, /docs/<slug>.md for the rest. */
export const markdownPath = (slug) => `/docs/${slug}.md`

/** `---` front matter with `key: value` lines, then the body. A page that's also an agent skill has `skill` (its
 * name) and `skill_description`; `nav_title` names it in the sidebar when its title is longer. */
export function parsePage(slug, source) {
  // Prices and credit costs come from the app (scripts/pricing.mjs)
  source = fillPricing(source, `${slug}.md`)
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
  if (meta.skill && !meta.skill_description) throw new Error(`content/docs/${slug}.md has a skill but no skill_description`)
  return {
    slug,
    title: meta.title,
    // The sidebar's shorter name, where the page's title is longer or a command
    navTitle: meta.nav_title || meta.title,
    description: meta.description,
    skill: meta.skill ? { name: meta.skill, description: meta.skill_description } : null,
    // Left out of the sidebar on purpose (`unlisted: true`): built at its address for those who have its link, but
    // not indexed, and not in llms.txt or the sitemap. A feature offered only on request (Codeberg) documents itself so.
    unlisted: meta.unlisted === 'true',
    body: match[2].trim(),
  }
}

/** Every page's slug (content/docs/ci/gitlab.md is ci/gitlab). */
export async function pageSlugs(dir = contentDir) {
  const out = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...(await pageSlugs(path)))
    else if (entry.name.endsWith('.md')) out.push(relative(contentDir, path).replace(/\.md$/, ''))
  }
  return out.sort()
}

export const readPage = async (slug) => parsePage(slug, await readFile(join(contentDir, `${slug}.md`), 'utf8'))

/** Links to other pages become full URLs of their Markdown copies, so an agent can follow them. A file the docs
 * show (an image: its name has an extension) is the file's own full URL. */
export const absoluteLinks = (body) =>
  body
    .replace(/\]\(\/docs\/([^)#]*?)\/?(#[^)]*)?\)/g, (link, path, hash = '') => {
      if (/\.[a-z0-9]+$/i.test(path)) return `](${SITE}/docs/${path}${hash})`
      const slug = path === '' ? 'index' : path
      return `](${SITE}${markdownPath(slug)}${hash})`
    })
    .replace(/\]\(\/(?!\/)/g, `](${SITE}/`)
