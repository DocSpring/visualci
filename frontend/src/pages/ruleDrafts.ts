import type { ScopedIgnoreRule } from '../api/types'

/** A rule as the settings form edits it: its text parts as lines, and `kept`, the parts the form doesn't show (masked
 * areas and PDF text patterns set over MCP), saved back unchanged. */
export type RuleDraft = {
  snapshots: string
  json_paths: string
  text_patterns: string
  kept?: Omit<ScopedIgnoreRule, 'snapshots' | 'json_paths' | 'text_patterns'>
}

const lines = (text: string) =>
  text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)

export const toRuleDrafts = (rules: ScopedIgnoreRule[]): RuleDraft[] =>
  rules.map(({ snapshots, json_paths, text_patterns, ...kept }) => ({
    snapshots,
    json_paths: (json_paths ?? []).join('\n'),
    text_patterns: (text_patterns ?? []).join('\n'),
    kept,
  }))

/** The rules to save: a rule left empty in the form is dropped, unless it keeps parts the form doesn't show. */
export const toRules = (rules: RuleDraft[]): ScopedIgnoreRule[] =>
  rules
    .map((r) => ({
      ...r.kept,
      snapshots: r.snapshots.trim(),
      json_paths: lines(r.json_paths),
      text_patterns: lines(r.text_patterns),
    }))
    .filter((r, i) => r.snapshots || r.json_paths.length || r.text_patterns.length || Object.keys(rules[i].kept ?? {}).length)
