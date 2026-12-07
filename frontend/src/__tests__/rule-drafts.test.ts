import { describe, expect, it } from 'vitest'
import { toRuleDrafts, toRules } from '../pages/ruleDrafts'

describe('ignore rule drafts', () => {
  it("keeps the parts the form doesn't show when a rule is saved", () => {
    const rules = [
      { snapshots: 'reports/**', json_paths: [], text_patterns: ['Sent \\d+'], pdf_text_patterns: ['0x[0-9a-f]+'] },
      { snapshots: 'ios/**', json_paths: [], text_patterns: [], region: { bottom: 150 } },
    ]
    const drafts = toRuleDrafts(rules)
    drafts[0].text_patterns = 'Sent \\d+\nat \\d{2}:\\d{2}'
    expect(toRules(drafts)).toEqual([
      { ...rules[0], text_patterns: ['Sent \\d+', 'at \\d{2}:\\d{2}'] },
      rules[1],
    ])
  })

  it('drops a rule left empty', () => {
    expect(toRules([{ snapshots: ' ', json_paths: '', text_patterns: '', kept: {} }])).toEqual([])
  })
})
