// unshot.mjs: which strings in a component count as shown, and when a comment exempts one.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { compare, exempt, normal, strings, typescript } from './unshot.mjs'

const ts = typescript(resolve(import.meta.dirname, '../..'))
const texts = (source) => strings(ts, 'x.tsx', source).map((s) => s.text)

test('JSX text, the props that render text, and title only on components', () => {
  const source = `export const A = () => (
    <Card title="Card heading">
      <span title="browser hover hint" aria-label="read aloud only" className="some class">Visible words</span>
      <input placeholder="Search projects" />
      <Field label="Project name" />
      <img alt="a picture" />
    </Card>
  )`
  assert.deepEqual(texts(source), ['card heading', 'visible words', 'search projects', 'project name'])
})

test("expressions inside JSX: conditions, fallbacks and a template's fixed parts, never calls or names", () => {
  const source = `export const A = ({ n, ok, name }) => (
    <p>
      {ok ? 'All checks passed' : \`\${n} checks failed\`}
      {name ?? 'Unnamed project'}
      {ok && 'Ready to merge'}
      {format(n, 'not shown')}
      {name}
    </p>
  )`
  assert.deepEqual(texts(source), ['all checks passed', 'checks failed', 'unnamed project', 'ready to merge'])
})

test('strings outside JSX, logs and single letters are not checked', () => {
  const source = `const label = 'not rendered here'
  console.log('a log line')
  export const A = () => <b>{'x'} {'·'} 3 / 5</b>`
  assert.deepEqual(texts(source), [])
})

test('normal folds entities, curly quotes, spacing and case as a screenshot shows them', () => {
  assert.equal(normal("Don&apos;t   wait&hellip;\n Now"), "don't wait... now")
  assert.equal(normal('It’s Ready'), "it's ready")
})

test('a reason with unshot: on the line, or in the comment lines just above, exempts a string', () => {
  const lines = [
    '<div>',
    '  {/* unshot: the upload error toast,',
    '      which needs a failing storage backend */}',
    '  <Toast>Upload failed</Toast>',
    '  <p>Shown</p>',
    '  <em>Rare</em> // unshot: only on leap days',
    '  // unshot:',
    '  <b>No reason given</b>',
  ]
  assert.equal(exempt(lines, 3), true)
  assert.equal(exempt(lines, 4), false, 'a string below an exempted one needs its own reason')
  assert.equal(exempt(lines, 5), true)
  assert.equal(exempt(lines, 7), false, 'unshot: needs a reason')
})

test('the before-list passes the strings it names, fails new ones, and fails its own lines once shot or gone', () => {
  const found = [
    { file: 'frontend/src/A.tsx', line: 3, text: 'old gap' },
    { file: 'frontend/src/A.tsx', line: 9, text: 'new gap' },
  ]
  const listed = new Set(['frontend/src/A.tsx: "old gap"', 'frontend/src/B.tsx: "shot since"'])
  const { added, stale } = compare(found, listed)
  assert.deepEqual(added.map((f) => f.text), ['new gap'])
  assert.deepEqual(stale, ['frontend/src/B.tsx: "shot since"'])
})

test('Help and Hint labels are read aloud only, so they are not checked', () => {
  assert.deepEqual(texts('export const A = () => <Help label="About this page">Shown in its popover</Help>'), ['shown in its popover'])
})
