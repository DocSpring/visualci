import { describe, expect, it } from 'vitest'
import entry from '../styles.css?raw'

// styles.css imports the parts in src/styles/, in order. Each is checked on its own: a rule can't span two files.
const parts = import.meta.glob<string>('../styles/*.css', { query: '?raw', import: 'default', eager: true })

// A rule left open (a merge that dropped a closing brace) swallows every rule after it, and nothing else catches it:
// the build and the type check pass. Each rule must close before the next one starts.
function checkClosed(name: string, styles: string) {
  const css = styles.replace(/\/\*[\s\S]*?\*\//g, '')
  // One entry per open block: the line it opened on, and whether it's an at-rule (@media), which may hold rules.
  const stack: { line: number; at: boolean }[] = []
  css.split('\n').forEach((text, i) => {
    const top = stack[stack.length - 1]
    if (/^[.#a-z:[*@]/i.test(text) && top && !top.at) {
      throw new Error(`${name}: line ${i + 1} ("${text.slice(0, 40)}") starts inside the rule opened on line ${top.line}`)
    }
    for (const c of text) {
      if (c === '{') stack.push({ line: i + 1, at: text.trimStart().startsWith('@') })
      else if (c === '}') stack.pop()
    }
  })
  expect(stack.map((b) => b.line), name).toEqual([])
}

describe('styles.css', () => {
  it('imports every part in src/styles/, each once', () => {
    const imported = [...entry.matchAll(/@import '\.\/styles\/([a-z-]+\.css)';/g)].map((m) => m[1])
    const files = Object.keys(parts).map((path) => path.replace('../styles/', ''))
    expect([...imported].sort()).toEqual([...files].sort())
    expect(new Set(imported).size).toBe(imported.length)
  })

  it('closes every rule before the next one starts', () => {
    checkClosed('styles.css', entry)
    for (const [path, css] of Object.entries(parts)) checkClosed(path, css)
  })
})
