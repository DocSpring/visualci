// The homepage's "Used in CI by" row (src/components/TrustedBy.tsx): projects that send VisualCI builds from their
// CI, listed in content/trusted-by.json. The row shows only once the list has a project from outside our team (an
// entry without `"team": true`); until then the build gives the page an empty list and asks GitHub nothing. Adding
// the first adopter is one entry: `name`, `url`, `repository` (its GitHub URL, for the star count) and, for a company
// that agreed to show it, `logo` (a file in public/trusted-by/). Our own entries drop off as outside adopters grow.
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { root } from './docs-source.mjs'

/** Star counts by repository URL, from the JSON file VISUALCI_TRUSTED_BY_STARS names, in place of GitHub's: CI's
 * screenshot and journeys runs pin them (scripts/screenshots/trusted-by-stars.json), so a repository gaining stars
 * never changes an unrelated pull request's screenshots. */
const pinned = process.env.VISUALCI_TRUSTED_BY_STARS
  ? JSON.parse(await readFile(process.env.VISUALCI_TRUSTED_BY_STARS, 'utf8'))
  : null

/** A GitHub repository's star count, or null (with a warning) when GitHub doesn't say: a missing count hides the
 * number, never the project or the build. */
async function stars(repository) {
  if (pinned) return pinned[repository] ?? null
  const path = repository?.match(/^https:\/\/github\.com\/([^/]+\/[^/]+?)\/?$/)?.[1]
  if (!path) return null
  const headers = { accept: 'application/vnd.github+json', 'user-agent': 'visualci-site-build' }
  if (process.env.GITHUB_TOKEN) headers.authorization = `Bearer ${process.env.GITHUB_TOKEN}`
  try {
    const response = await fetch(`https://api.github.com/repos/${path}`, { headers, signal: AbortSignal.timeout(10000) })
    if (response.ok) return (await response.json()).stargazers_count ?? null
    console.warn(`trusted-by: ${path}'s star count: HTTP ${response.status}`)
  } catch (e) {
    console.warn(`trusted-by: ${path}'s star count: ${e.message}`)
  }
  return null
}

/** The row's projects, in the list's order, or none while every one is ours. */
export async function trustedBy() {
  const list = JSON.parse(await readFile(join(root, 'content', 'trusted-by.json'), 'utf8'))
  if (list.every((p) => p.team)) return []
  return Promise.all(list.map(async (p) => ({ name: p.name, url: p.url, logo: p.logo ?? null, stars: await stars(p.repository) })))
}
