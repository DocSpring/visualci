// Code in the docs that comes from a real, tested file says so, and must be that file word for word:
//
//   <!-- example: clients/gallery/python/examples/flask/app.py -->          the whole file
//   <!-- example: clients/gallery/python/examples/flask/app.py#route -->    the lines between `region: route` and
//                                                                          `endregion: route` (in any comment syntax)
//
// followed by the fenced code block. Region marker lines are left out of what the docs show, and a region is shown
// from its own indent. The gallery guides (content/docs/gallery/) put every block of code but shell commands behind
// such a marker, so each snippet runs in its package's tests. src/__tests__/docs-examples.test.ts checks them.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const repo = join(import.meta.dirname, '../..')
const docs = join(repo, 'frontend/content/docs')

function pages(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? pages(path) : name.endsWith('.md') ? [path] : []
  })
}

const MARKER = /^(region|endregion): ([\w-]+)$/
/** A region marker line's kind and name (`// region: route` → ['region', 'route']), or null. */
const marker = (line) => {
  const m = MARKER.exec(line.replace(/^\s*(\/\/|#|<!--|\{#|\{\{!--|--|\/\*)\s*/, '').replace(/\s*(-->|#\}|--\}\}|\*\/)\s*$/, ''))
  return m ? [m[1], m[2]] : null
}
const isMarker = (line) => marker(line) !== null

/** A file, or one region of it, without its region marker lines. */
export function exampleText(file, region) {
  const lines = readFileSync(join(repo, file), 'utf8').replace(/\n$/, '').split('\n')
  let body = lines
  if (region) {
    const is = (l, kind) => marker(l)?.[0] === kind && marker(l)?.[1] === region
    const start = lines.findIndex((l) => is(l, 'region'))
    const end = lines.findIndex((l, i) => i > start && is(l, 'endregion'))
    if (start < 0 || end < 0) throw new Error(`${file} has no region ${region}`)
    body = lines.slice(start + 1, end)
    const indent = Math.min(...body.filter((l) => l.trim()).map((l) => l.match(/^ */)[0].length))
    body = body.map((l) => l.slice(indent))
  }
  return body.filter((l) => !isMarker(l)).join('\n')
}

/** Every fenced block of every docs page: its page, line, language, code, and the example it says it is. */
export function docsBlocks() {
  return pages(docs).flatMap((page) => {
    const lines = readFileSync(page, 'utf8').split('\n')
    const out = []
    for (let i = 0; i < lines.length; i++) {
      // A fence of three or more backticks, closed by one at least as long (a page that shows a fence uses four).
      const open = /^(`{3,})(\S*)/.exec(lines[i])
      if (!open) continue
      const end = lines.findIndex((l, j) => j > i && /^`+\s*$/.test(l) && l.trim().length >= open[1].length)
      if (end < 0) throw new Error(`${relative(repo, page)}:${i + 1}: a code block that's never closed`)
      let k = i - 1
      while (k >= 0 && lines[k].trim() === '') k--
      const example = /^<!-- example: (\S+) -->$/.exec(lines[k] ?? '')?.[1]
      out.push({ page: relative(repo, page), line: i + 1, lang: open[2], code: lines.slice(i + 1, end).join('\n'), example })
      i = end
    }
    return out
  })
}
