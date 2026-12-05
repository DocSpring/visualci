// The CLI release the docs install: `{{cli_version}}` in a page's Markdown (VISUALCI_VERSION={{cli_version}},
// the pinned github-action@v{{cli_version}} tag) is filled in at build time with the newest published
// release, so the docs never pin an old one or a CLI nobody can download yet (a release goes out after CI on main
// passes, .github/workflows/release.yml, later than the site deploys). The generated skills (scripts/skills.mjs) are
// committed, so they say x.y.z and where to find the newest release instead.
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { root } from './docs-source.mjs'

export const PLACEHOLDER = /\{\{cli_version\}\}/g
// `{{cli_sha256}}`: the SHA-256 of that release's Linux x86_64 download, which the CI snippets check before running
// anything (`sha256sum -c`), so a pinned snippet installs exactly the build someone reviewed.
export const SHA256_PLACEHOLDER = /\{\{cli_sha256\}\}/g
export const LINUX_TARBALL = 'visualci-x86_64-unknown-linux-musl.tar.gz'
export const fillCliVersion = (text, version, sha256) =>
  text.replace(PLACEHOLDER, version).replace(SHA256_PLACEHOLDER, sha256)

let cachedSha

/** The SHA-256 of the newest release's Linux x86_64 download, from the `.sha256` file published with it.
 * VISUALCI_CLI_SHA256 overrides it. In CI, or with VISUALCI_CLI_VERSION set, the build fails when GitHub can't say; elsewhere it's 64 zeros, with a
 * warning. */
export function latestCliSha256() {
  cachedSha ??= resolveSha()
  return cachedSha
}

/** The SHA-256 of `version`'s Linux x86_64 download, or why it couldn't be read. */
export async function releaseSha256(version) {
  const url = `https://github.com/DocSpring/visualci/releases/download/v${version}/${LINUX_TARBALL}.sha256`
  let reason = ''
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(15000) })
      if (response.ok) {
        const sha = (await response.text()).trim().split(/\s+/)[0]
        if (/^[0-9a-f]{64}$/.test(sha)) return { sha }
        reason = `${url} doesn't hold a SHA-256`
        break
      }
      reason = `${url}: HTTP ${response.status}`
    } catch (e) {
      reason = `${url}: ${e.message}`
    }
  }
  return { reason }
}

async function resolveSha() {
  const given = process.env.VISUALCI_CLI_SHA256
  if (given) {
    if (!/^[0-9a-f]{64}$/.test(given)) throw new Error(`VISUALCI_CLI_SHA256 isn't a SHA-256: ${given}`)
    return given
  }
  const version = await latestCliVersion()
  const { sha, reason } = await releaseSha256(version)
  if (sha) return sha
  if (process.env.CI || process.env.VISUALCI_CLI_VERSION) throw new Error(`couldn't read CLI ${version}'s checksum for the docs (${reason}); set VISUALCI_CLI_SHA256`)
  console.warn(`couldn't read CLI ${version}'s checksum (${reason}): the docs say 64 zeros`)
  return '0'.repeat(64)
}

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
