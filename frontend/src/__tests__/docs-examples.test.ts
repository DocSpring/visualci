// @vitest-environment node
// Code in the docs that comes from a real, tested file says so, and must be that file word for word:
//
//   <!-- example: clients/gallery/python/examples/flask/app.py -->          the whole file
//   <!-- example: clients/gallery/python/examples/flask/app.py#route -->    the lines between `region: route` and
//                                                                          `endregion: route` (in any comment syntax)
//
// followed by the fenced code block. Region marker lines are left out of what the docs show. The gallery guides
// (content/docs/gallery/) put every block of code behind such a marker, so each snippet runs in its package's tests.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { describe, expect, it } from 'vitest'

const repo = join(import.meta.dirname, '../../..')
const docs = join(repo, 'frontend/content/docs')

function pages(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? pages(path) : name.endsWith('.md') ? [path] : []
  })
}

const MARKER = /^(region|endregion): [\w-]+$/
const isMarker = (line: string) => MARKER.test(line.replace(/^\s*(\/\/|#|<!--|\{#|\{\{!--|--|\/\*)\s*/, '').replace(/\s*(-->|#\}|--\}\}|\*\/)\s*$/, ''))

/** A file, or one region of it, without its region marker lines. */
export function exampleText(file: string, region?: string): string {
  const lines = readFileSync(join(repo, file), 'utf8').replace(/\n$/, '').split('\n')
  let body = lines
  if (region) {
    const start = lines.findIndex((l) => isMarker(l) && l.includes(`region: ${region}`) && !l.includes('endregion'))
    const end = lines.findIndex((l, i) => i > start && isMarker(l) && l.includes(`endregion: ${region}`))
    if (start < 0 || end < 0) throw new Error(`${file} has no region ${region}`)
    body = lines.slice(start + 1, end)
    // A region indented inside a block: the docs show it from its own indent.
    const indent = Math.min(...body.filter((l) => l.trim()).map((l) => l.match(/^ */)![0].length))
    body = body.map((l) => l.slice(indent))
  }
  return body.filter((l) => !isMarker(l)).join('\n')
}

interface Block {
  page: string
  line: number
  lang: string
  code: string
  example?: string
}

/** Every fenced block of a page, with the example it says it is. */
export function blocks(page: string): Block[] {
  const lines = readFileSync(page, 'utf8').split('\n')
  const out: Block[] = []
  for (let i = 0; i < lines.length; i++) {
    const open = /^```(\S*)/.exec(lines[i])
    if (!open) continue
    const end = lines.findIndex((l, j) => j > i && l.startsWith('```'))
    let k = i - 1
    while (k >= 0 && lines[k].trim() === '') k--
    const example = /^<!-- example: (\S+) -->$/.exec(lines[k] ?? '')?.[1]
    out.push({ page: relative(repo, page), line: i + 1, lang: open[1], code: lines.slice(i + 1, end).join('\n'), example })
    i = end
  }
  return out
}

// What a guide may show without a file behind it: commands to run, and the lines that pin a package.
const FREE = new Set(['sh', 'shell', 'bash', 'text', 'console'])

describe('docs examples', () => {
  const all = pages(docs).flatMap(blocks)

  it('show their files word for word', () => {
    const wrong = all
      .filter((b) => b.example)
      .flatMap((b) => {
        const [file, region] = b.example!.split('#')
        return exampleText(file, region) === b.code ? [] : [`${b.page}:${b.line} isn't ${b.example}`]
      })
    expect(wrong).toEqual([])
  })

  it('cover every block of code in the gallery guides', () => {
    const loose = all
      .filter((b) => b.page.startsWith('frontend/content/docs/gallery/') && !b.example && !FREE.has(b.lang))
      .map((b) => `${b.page}:${b.line} (${b.lang || 'no language'})`)
    expect(loose).toEqual([])
  })
})
