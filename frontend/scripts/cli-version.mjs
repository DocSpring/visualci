// The CLI release the docs install: `{{cli_version}}` in a page's Markdown (VISUALCI_VERSION={{cli_version}},
// DocSpring/visualci/clients/github-action@v{{cli_version}}) is filled in at build time with the newest published
// release, so the docs never pin an old one or a CLI nobody can download yet (a release goes out after CI on main
// passes, .github/workflows/release.yml, later than the site deploys). The generated skills (scripts/skills.mjs) are
// committed, so they say x.y.z and where to find the newest release instead.
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { root } from './docs-source.mjs'

export const PLACEHOLDER = /\{\{cli_version\}\}/g
export const fillCliVersion = (text, version) => text.replace(PLACEHOLDER, version)

let cached

/** The newest published CLI release (`0.2.24`). VISUALCI_CLI_VERSION overrides it. In CI the build fails when GitHub
 * can't say; elsewhere (a dev server, a local build) it falls back to the workspace version with a warning. */
export function latestCliVersion() {
  cached ??= resolve()
  return cached
}

async function resolve() {
  if (process.env.VISUALCI_CLI_VERSION) return process.env.VISUALCI_CLI_VERSION.replace(/^v/, '')
  const headers = { accept: 'application/vnd.github+json', ...(process.env.GITHUB_TOKEN ? { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {}) }
  let reason = ''
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      const response = await fetch('https://api.github.com/repos/DocSpring/visualci/releases/latest', { headers, signal: AbortSignal.timeout(15000) })
      if (response.ok) {
        const tag = (await response.json()).tag_name ?? ''
        if (/^v\d+\.\d+\.\d+$/.test(tag)) return tag.slice(1)
        reason = `the latest release's tag is ${JSON.stringify(tag)}`
        break
      }
      reason = `HTTP ${response.status}`
    } catch (e) {
      reason = e.message
    }
  }
  if (process.env.CI) throw new Error(`couldn't find VisualCI's latest CLI release for the docs (${reason}); set VISUALCI_CLI_VERSION to build anyway`)
  const cargo = await readFile(join(root, '../Cargo.toml'), 'utf8').catch(() => {
    throw new Error(`couldn't find VisualCI's latest CLI release for the docs (${reason}), and there's no Cargo.toml: set VISUALCI_CLI_VERSION`)
  })
  const version = cargo.match(/^version = "(.*)"/m)[1]
  console.warn(`couldn't find VisualCI's latest CLI release (${reason}): the docs say ${version}, the workspace version`)
  return version
}
