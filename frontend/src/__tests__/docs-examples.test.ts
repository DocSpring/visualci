// @vitest-environment node
// Code in the docs that comes from a tested file is that file word for word, and the gallery guides show no code
// without one (scripts/docs-examples.mjs).
import { describe, expect, it } from 'vitest'
import { docsBlocks, exampleText } from '../../scripts/docs-examples.mjs'

// What a guide may show without a file behind it: commands to run.
const FREE = new Set(['sh', 'shell', 'bash', 'text', 'console'])

describe('docs examples', () => {
  const all = docsBlocks()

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
