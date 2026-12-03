import { describe, expect, it } from 'vitest'
import styles from '../styles.css?raw'

// A rule left open (a merge that dropped a closing brace) swallows every rule after it, and nothing else catches it:
// the build and the type check pass. Each rule must close before the next one starts.
describe('styles.css', () => {
  it('closes every rule before the next one starts', () => {
    const css = styles.replace(/\/\*[\s\S]*?\*\//g, '')
    // One entry per open block: the line it opened on, and whether it's an at-rule (@media), which may hold rules.
    const stack: { line: number; at: boolean }[] = []
    css.split('\n').forEach((text, i) => {
      const top = stack[stack.length - 1]
      if (/^[.#a-z:[*@]/i.test(text) && top && !top.at) {
        throw new Error(`line ${i + 1} ("${text.slice(0, 40)}") starts inside the rule opened on line ${top.line}`)
      }
      for (const c of text) {
        if (c === '{') stack.push({ line: i + 1, at: text.trimStart().startsWith('@') })
        else if (c === '}') stack.pop()
      }
    })
    expect(stack.map((b) => b.line)).toEqual([])
  })
})
