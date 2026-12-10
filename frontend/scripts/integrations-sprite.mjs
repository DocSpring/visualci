// public/integrations.svg: the landing page's integration logos (src/lib/integrations.ts) as SVG symbols, so their
// paths stay out of the script every page loads (scripts/js-budget.mjs). Simple Icons gives most; the rest are in
// src/components/integration-marks.ts. After changing the list, run `node scripts/integrations-sprite.mjs` and commit
// the file: src/__tests__/integrations-sprite.test.ts fails while it's out of date.
import { writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import * as simpleIcons from 'simple-icons'
import * as marks from '../src/components/integration-marks.ts'
import { integrationRows } from '../src/lib/integrations.ts'

function path(icon) {
  if (marks[icon]) return marks[icon].path
  const key = `si${icon[0].toUpperCase()}${icon.slice(1)}`
  if (!simpleIcons[key]) throw new Error(`no logo "${icon}": not in Simple Icons (${key}) or integration-marks.ts`)
  return simpleIcons[key].path
}

export function sprite() {
  const seen = new Map()
  for (const row of integrationRows) for (const logo of row.logos) seen.set(logo.icon, logo.viewBox)
  const symbols = [...seen].map(
    ([icon, viewBox]) => `<symbol id="${icon}" viewBox="${viewBox}"><path fill="currentColor" d="${path(icon)}"/></symbol>`,
  )
  return `<svg xmlns="http://www.w3.org/2000/svg">\n${symbols.join('\n')}\n</svg>\n`
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  writeFileSync(fileURLToPath(new URL('../public/integrations.svg', import.meta.url)), sprite())
}
