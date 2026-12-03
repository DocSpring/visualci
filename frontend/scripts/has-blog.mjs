// Whether the blog (content/blog, scripts/blog.mjs) has a published post, for vite.config.ts: the footer links /blog/
// only when it exists. Drafts count when `drafts` is true (VISUALCI_BLOG_DRAFTS=1), as in the prerender.
import { readdirSync, readFileSync } from 'node:fs'

export function hasBlog(drafts) {
  const dir = new URL('../content/blog/', import.meta.url)
  let names
  try {
    names = readdirSync(dir).filter((n) => n.endsWith('.md'))
  } catch {
    return false
  }
  return names.some((n) => {
    const frontMatter = readFileSync(new URL(n, dir), 'utf8').split('\n---', 1)[0]
    return drafts || !/^draft:\s*true\s*$/m.test(frontMatter)
  })
}
