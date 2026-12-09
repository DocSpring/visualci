import { describe, expect, it } from 'vitest'
import { ICON_WEIGHTS, keepWeights } from '../../scripts/icon-weights.mjs'
import check from '../../node_modules/@phosphor-icons/react/dist/defs/Check.es.js?raw'

const sources = import.meta.glob<string>(['../**/*.{ts,tsx}', '!../__tests__/**'], { query: '?raw', import: 'default', eager: true })

describe('icon weights', () => {
  it('the build keeps every weight the app draws', () => {
    const used = new Set<string>()
    for (const code of Object.values(sources)) {
      for (const m of code.matchAll(/\bweight(?:=|:\s*)\{?\s*['"]([a-z]+)['"]/g)) used.add(m[1])
      // A weight chosen at run time can't be checked here
      expect(code).not.toMatch(/\bweight=\{(?!['"])/)
    }
    expect([...used].filter((w) => !ICON_WEIGHTS.includes(w))).toEqual([])
  })

  it("cut an icon's definitions to those weights", () => {
    const cut = keepWeights(check)
    expect([...cut.matchAll(/^ {4}"([a-z]+)",$/gm)].map((m) => m[1]).sort()).toEqual([...ICON_WEIGHTS].sort())
    expect(cut).toMatch(/new Map\(\[\n[\s\S]*\]\n\]\);\nexport/)
    // Still JavaScript: the entries keep their commas, the last none
    expect(() => new Function(cut.replace(/^import[^\n]*\n/gm, '').replace(/export \{[\s\S]*$/, ''))).not.toThrow()
  })

  it('stop the build on a layout it does not know', () => {
    expect(() => keepWeights('export default new Map([])')).toThrow(/six weights/)
  })
})
