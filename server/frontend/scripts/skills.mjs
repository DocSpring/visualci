// VisualCI's agent skills (skills/<name>/SKILL.md at the repository's root), generated from the docs pages that have a
// `skill` and `skill_description` in their front matter, so a skill always says what its page says. The `visualci`
// skill also lists every other skill, so an agent that loads it finds the right one.
//
//   node scripts/skills.mjs           write skills/
//   node scripts/skills.mjs --check   fail when skills/ isn't what the pages generate (CI runs this)
//
// The repository's root is also the Claude Code plugin (.claude-plugin/, .mcp.json), `npx skills add DocSpring/visualci`
// reads skills/, scripts/site.mjs publishes them at visualci.com/.well-known/agent-skills/, and the MCP server's
// get_skill tool embeds them.
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { SITE, absoluteLinks, markdownPath, pageSlugs, readPage, root } from './docs-source.mjs'

export const skillsDir = join(root, '../../skills')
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
      `<!-- Generated from server/frontend/content/docs/${page.slug}.md by server/frontend/scripts/skills.mjs. Edit the page. -->`,
      `# ${page.title}`,
      absoluteLinks(page.body),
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
  const current = await existing()
  if (process.argv.includes('--check')) {
    const stale = [...current.keys()].filter((name) => !skills.has(name))
    const differ = [...skills].filter(([name, text]) => current.get(name) !== text).map(([name]) => name)
    if (stale.length || differ.length) {
      console.error(
        `skills/ is out of date (${[...differ.map((n) => `${n} differs`), ...stale.map((n) => `${n} has no page`)].join(', ')}). ` +
          'Run node scripts/skills.mjs in server/frontend and commit skills/.',
      )
      process.exit(1)
    }
    console.log(`skills/: ${skills.size} skills, all generated from their docs pages`)
  } else {
    for (const name of current.keys()) if (!skills.has(name)) await rm(join(skillsDir, name), { recursive: true })
    for (const [name, text] of skills) {
      await mkdir(join(skillsDir, name), { recursive: true })
      await writeFile(join(skillsDir, name, 'SKILL.md'), text)
    }
    console.log(`wrote skills/: ${skills.size} skills`)
  }
}
