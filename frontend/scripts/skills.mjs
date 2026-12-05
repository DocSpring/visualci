// VisualCI's agent skills (plugin/skills/<name>/SKILL.md), generated from the docs pages that have a
// `skill` and `skill_description` in their front matter, so a skill always says what its page says. The `visualci`
// skill also lists every other skill, so an agent that loads it finds the right one.
//
//   node scripts/skills.mjs           write plugin/skills/ and the plugin files
//   node scripts/skills.mjs --check   fail when they aren't what the pages generate (CI runs this)
//
// plugin/ is the plugin for each agent that installs from a repository, all with the same skills and MCP server:
// Claude Code (plugin/.claude-plugin/plugin.json and plugin/.mcp.json, the source) and Cursor (plugin/.cursor-plugin/).
// It holds only Markdown, JSON and an image, as the Claude plugin directory requires of an unverified organization's
// plugin. The repository's root holds each agent's marketplace (.claude-plugin/ and .cursor-plugin/marketplace.json,
// pointing at plugin/) and the Gemini CLI extension (gemini-extension.json, GEMINI.md, and skills, a link to
// plugin/skills), which installs from the root. This script writes the Cursor and Gemini files from the Claude
// plugin's manifest so their names and descriptions never drift.
//
// No manifest carries a version, so no pull request bumps one (two pull requests that each bumped it always
// conflicted). Claude Code then versions the plugin by its commit, so every commit to main is a new version, which
// auto-update or `claude plugin update` installs; a version that stayed the same would keep users on their cached copy. Cursor's version is optional.
// Gemini CLI wants one in gemini-extension.json, but an extension installed from git updates on the repository's
// latest commit whatever it says, so it stays GEMINI_VERSION. `npx skills add DocSpring/visualci` reads
// the skills, scripts/site.mjs publishes them at visualci.com/.well-known/agent-skills/, and the MCP server's
// get_skill tool embeds them.
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { LINUX_TARBALL, PLACEHOLDER, fillCliVersion } from './cli-version.mjs'
import { SITE, absoluteLinks, markdownPath, pageSlugs, readPage, root } from './docs-source.mjs'

const PLACEHOLDER_TEST = (text) => text.search(PLACEHOLDER) >= 0

const PLUGIN = 'plugin'
// Gemini CLI's extension version, which never changes (see above).
const GEMINI_VERSION = '0.1.72'
const omit = (o, key) => Object.fromEntries(Object.entries(o).filter(([k]) => k !== key))
export const skillsDir = join(root, '..', PLUGIN, 'skills')
const MAIN = 'visualci'

/** Every skill, by name: its SKILL.md, from its docs page. */
export async function generateSkills() {
  const pages = (await Promise.all((await pageSlugs()).map(readPage))).filter((p) => p.skill)
  const problems = []
  const names = new Set()
  for (const { slug, skill } of pages) {
    if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(skill.name) || skill.name.length > 64) problems.push(`${slug}: bad skill name ${skill.name}`)
    if (names.has(skill.name)) problems.push(`${slug}: skill ${skill.name} is taken`)
    names.add(skill.name)
    if (skill.description.length > 1024) problems.push(`${slug}: skill_description is over 1,024 characters`)
    if (!/Use when /.test(skill.description)) problems.push(`${slug}: skill_description has no "Use when ..."`)
  }
  if (!names.has(MAIN)) problems.push(`no page has skill: ${MAIN}`)
  if (problems.length) throw new Error(`skills: ${problems.join('; ')}`)

  const others = pages.filter((p) => p.skill.name !== MAIN).sort((a, b) => a.skill.name.localeCompare(b.skill.name))
  const skills = new Map()
  for (const page of pages) {
    const url = `${SITE}${markdownPath(page.slug)}`
    const parts = [
      `---\nname: ${page.skill.name}\ndescription: ${JSON.stringify(page.skill.description)}\nlicense: Apache-2.0\nmetadata:\n  docs: ${url}\n---`,
      `<!-- Generated from frontend/content/docs/${page.slug}.md by frontend/scripts/skills.mjs. Edit the page. -->`,
      `# ${page.title}`,
      ...(PLACEHOLDER_TEST(page.body)
        ? [
            'Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), ' +
              `and <sha256> with the checksum in that release's ${LINUX_TARBALL}.sha256. The snippet checks the download ` +
              'against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use ' +
              `${LINUX_TARBALL.replace('x86_64', 'aarch64')} and its checksum instead.`,
          ]
        : []),
      absoluteLinks(fillCliVersion(page.body, 'x.y.z', '<sha256>')),
    ]
    if (page.skill.name === MAIN) {
      parts.push(
        `## VisualCI's other skills\n\nLoad the one for the user's CI provider and test tools:\n\n${others
          .map((p) => `- \`${p.skill.name}\`: ${p.description}`)
          .join('\n')}`,
      )
    }
    parts.push(`This skill is the page ${url}. All of VisualCI's documentation: ${SITE}/llms.txt`)
    skills.set(page.skill.name, `${parts.join('\n\n')}\n`)
  }
  return skills
}

const repoRoot = join(root, '..')

/** The marketplaces, the Cursor plugin and the Gemini CLI extension, by path from the repository's root, from the Claude
 * plugin. */
export async function generatePluginFiles() {
  const claude = JSON.parse(await readFile(join(repoRoot, PLUGIN, '.claude-plugin/plugin.json'), 'utf8'))
  if ('version' in claude) throw new Error(`${PLUGIN}/.claude-plugin/plugin.json has a version: take it out, Claude Code versions the plugin by its commit (no pull request bumps it)`)
  const market = JSON.parse(await readFile(join(repoRoot, '.claude-plugin/marketplace.json'), 'utf8'))
  const mcp = JSON.parse(await readFile(join(repoRoot, PLUGIN, '.mcp.json'), 'utf8')).mcpServers
  const json = (v) => `${JSON.stringify(v, null, 2)}\n`
  const servers = (key) => Object.fromEntries(Object.entries(mcp).map(([name, s]) => [name, { [key]: s.url }]))
  const remote = Object.fromEntries(Object.entries(mcp).map(([name, s]) => [name, { type: 'http', url: s.url }]))
  const files = new Map()
  // Claude Code's marketplace, which `claude plugin marketplace add DocSpring/visualci` reads: one plugin, plugin/.
  files.set(
    '.claude-plugin/marketplace.json',
    json({ ...market, plugins: [{ ...omit(market.plugins[0], 'version'), name: claude.name, description: claude.description, source: `./${PLUGIN}` }] }),
  )
  files.set(
    `${PLUGIN}/.cursor-plugin/plugin.json`,
    json({
      name: claude.name,
      displayName: claude.displayName,
      description: claude.description,
      author: { name: claude.author.name },
      publisher: claude.author.name,
      homepage: claude.homepage,
      repository: claude.repository,
      license: claude.license,
      keywords: claude.keywords,
      category: 'developer-tools',
      logo: './logo.svg',
      skills: './skills/',
      mcpServers: './.cursor-plugin/mcp.json',
    }),
  )
  // A team can import the repository as a Cursor team marketplace holding this one plugin.
  files.set(
    '.cursor-plugin/marketplace.json',
    json({
      name: market.name,
      owner: { name: market.owner.name },
      metadata: { description: market.description },
      plugins: [{ name: claude.name, source: `./${PLUGIN}`, description: claude.description }],
    }),
  )
  // Cursor infers the transport from `url`; Gemini CLI takes Claude's shape (`type: http` and `url`).
  files.set(`${PLUGIN}/.cursor-plugin/mcp.json`, json({ mcpServers: servers('url') }))
  files.set(`${PLUGIN}/logo.svg`, await readFile(join(root, 'public/favicon.svg'), 'utf8'))
  files.set(
    'gemini-extension.json',
    json({
      name: claude.name,
      version: GEMINI_VERSION,
      description: claude.description,
      mcpServers: remote,
      contextFileName: 'GEMINI.md',
    }),
  )
  files.set(
    'GEMINI.md',
    [
      `<!-- Generated by frontend/scripts/skills.mjs from plugin/.claude-plugin/plugin.json. -->`,
      `# VisualCI`,
      `${claude.description}`,
      `The \`${Object.keys(mcp)[0]}\` MCP server lists builds, shows what changed and approves or rejects it. Sign in with \`/mcp auth ${Object.keys(mcp)[0]}\`.`,
      `Start with the \`${MAIN}\` skill: it sets VisualCI up and picks the skill for the user's CI provider and test tools.`,
    ].join('\n\n') + '\n',
  )
  return files
}

async function existing() {
  const out = new Map()
  for (const entry of await readdir(skillsDir, { withFileTypes: true }).catch(() => [])) {
    if (!entry.isDirectory()) continue
    out.set(entry.name, await readFile(join(skillsDir, entry.name, 'SKILL.md'), 'utf8').catch(() => ''))
  }
  return out
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const skills = await generateSkills()
  const plugins = await generatePluginFiles()
  const current = await existing()
  if (process.argv.includes('--check')) {
    const stale = [...current.keys()].filter((name) => !skills.has(name))
    const differ = [...skills].filter(([name, text]) => current.get(name) !== text).map(([name]) => name)
    for (const [path, text] of plugins) {
      if ((await readFile(join(repoRoot, path), 'utf8').catch(() => '')) !== text) differ.push(path)
    }
    if (stale.length || differ.length) {
      console.error(
        `plugin/skills/ or the plugin files are out of date (${[...differ.map((n) => `${n} differs`), ...stale.map((n) => `${n} has no page`)].join(', ')}). ` +
          'Run node scripts/skills.mjs in frontend and commit plugin/ and the plugin files.',
      )
      process.exit(1)
    }
    console.log(`plugin/skills/: ${skills.size} skills, all generated from their docs pages; the marketplaces and the Cursor and Gemini plugins match`)
  } else {
    for (const name of current.keys()) if (!skills.has(name)) await rm(join(skillsDir, name), { recursive: true })
    for (const [name, text] of skills) {
      await mkdir(join(skillsDir, name), { recursive: true })
      await writeFile(join(skillsDir, name, 'SKILL.md'), text)
    }
    for (const [path, text] of plugins) {
      await mkdir(join(repoRoot, path, '..'), { recursive: true })
      await writeFile(join(repoRoot, path), text)
    }
    console.log(`wrote plugin/skills/: ${skills.size} skills, the marketplaces, and the Cursor and Gemini plugins`)
  }
}
