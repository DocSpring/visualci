// UI text no screenshot shows (sc-12747). Each string a person sees in frontend/src's components (JSX text, the props
// that render text, the strings inside JSX expressions; an interpolated string by its fixed parts) must appear in the
// text of at least one screenshot capture.mjs took (--text), or carry a reason it can't:
//
//   {/* unshot: the upload error toast, which needs a failing storage backend */}
//   // unshot: ...       on the string's line or in the comment lines just above it
//
// so a state with no screenshot can't reach the queue unseen: #831 shipped one, and four more slipped through on 11 and
// 12 Dec 2026. aria-* text, alt text, class names, keys and log strings aren't shown, so they aren't checked.
//
// The strings no shot showed when this check started (13 Dec 2026) are listed in unshot-before.txt, which only shrinks:
// shoot one, or delete it from the component, and delete its line in the same change (the check fails until you do).
//
//   node unshot.mjs --text <capture's text dir> [--root <repo>]   lists new unshot strings and stale lines of
//                                                                 unshot-before.txt; exit 1 when there are any
//   node unshot.mjs --strings [--root <repo>]                      lists every string it checks
//
// Tests: unshot.test.mjs.
import { execFileSync } from 'node:child_process'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))

// Props whose value a person reads on the screen. `title` only on our components (Tooltip, Dialog, Card): on an HTML
// element it's the browser's hover hint, which no screenshot can show.
const SHOWN_PROPS = new Set(['label', 'placeholder', 'description', 'heading', 'subtitle', 'hint', 'caption', 'message'])
const COMPONENT_PROPS = new Set(['title'])
// Props of ours that only name a control for a screen reader: Help's "?", Hint's trigger and the slider's divider
const READ_ALOUD = new Set(['Help.label', 'Hint.label', 'SliderStage.label'])

/** TypeScript's parser, from the frontend's dependencies. */
export function typescript(root) {
  return createRequire(join(root, 'frontend', 'package.json'))('typescript')
}

const ENTITIES = { nbsp: ' ', amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", lsquo: "'", rsquo: "'", ldquo: '"', rdquo: '"',
  hellip: '...', mdash: '\u2014', ndash: '\u2013', middot: '\u00b7', times: '\u00d7', rarr: '\u2192', larr: '\u2190', bull: '\u2022', copy: '\u00a9' }

/** A string as a reader sees it: entities decoded, quotes straightened, spaces collapsed, lower case (CSS cases text). */
export function normal(text) {
  return text
    .replace(/&#(x?)([0-9a-f]+);/gi, (_, hex, n) => String.fromCodePoint(parseInt(n, hex ? 16 : 10)))
    .replace(/&([a-z]+);/gi, (m, name) => ENTITIES[name.toLowerCase()] ?? m)
    .replace(/[\u2018\u2019]/g, "'")
    .replace(/[\u201c\u201d]/g, '"')
    .replace(/\u2026/g, '...')
    .replace(/\s+/g, ' ')
    .trim()
    .toLowerCase()
}

// Worth checking: two letters or more. A lone word fragment ("s" of a plural, "x") matches anything.
const worth = (text) => /\p{L}.*\p{L}/su.test(text)

/** Every shown string in one TSX file: [{ text, line, exempt }]. */
export function strings(ts, file, source) {
  const sf = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX)
  const lines = source.split('\n')
  const out = []
  let from = 'text'
  const add = (node, text) => {
    if (!worth(text)) return
    const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line
    out.push({ text: normal(text), line: line + 1, exempt: exempt(lines, line), from })
  }
  // The strings an expression can render: literals, a template's fixed parts, either side of a condition or a
  // fallback. Calls, maps and names are followed no further: what they return is shown elsewhere or isn't text.
  const fromExpression = (node) => {
    if (!node) return
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) add(node, node.text)
    else if (ts.isTemplateExpression(node)) {
      add(node.head, node.head.text)
      for (const span of node.templateSpans) {
        fromExpression(span.expression)
        add(span.literal, span.literal.text)
      }
    } else if (ts.isConditionalExpression(node)) {
      fromExpression(node.whenTrue)
      fromExpression(node.whenFalse)
    } else if (ts.isBinaryExpression(node)) {
      const op = node.operatorToken.kind
      if (op === ts.SyntaxKind.AmpersandAmpersandToken) fromExpression(node.right)
      else if (op === ts.SyntaxKind.BarBarToken || op === ts.SyntaxKind.QuestionQuestionToken) {
        fromExpression(node.left)
        fromExpression(node.right)
      } else if (op === ts.SyntaxKind.PlusToken) {
        fromExpression(node.left)
        fromExpression(node.right)
      }
    } else if (ts.isParenthesizedExpression(node)) fromExpression(node.expression)
  }
  const visit = (node) => {
    if (ts.isJsxText(node)) add(node, node.text)
    else if (ts.isJsxExpression(node) && node.parent && (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent)))
      fromExpression(node.expression)
    else if (ts.isJsxAttribute(node)) {
      const name = node.name.getText(sf)
      const tag = node.parent.parent.tagName.getText(sf)
      const component = /^[A-Z]/.test(tag) || tag.includes('.')
      if (!READ_ALOUD.has(`${tag}.${name}`) && (SHOWN_PROPS.has(name) || (component && COMPONENT_PROPS.has(name)))) {
        const init = node.initializer
        from = `${tag}.${name}`
        if (init && ts.isStringLiteral(init)) add(init, init.text)
        else if (init && ts.isJsxExpression(init)) fromExpression(init.expression)
        from = 'text'
      }
      return
    }
    ts.forEachChild(node, visit)
  }
  visit(sf)
  return out
}

/** Whether line `i` (0-based) or the comment lines just above it give a reason with `unshot:`. */
export function exempt(lines, i) {
  const reason = /unshot:\s*\S/
  if (reason.test(lines[i])) return true
  for (let j = i - 1; j >= 0; j--) {
    const line = lines[j].trim()
    const comment = /^(\/\/|\/\*|\*|\{\s*\/\*)/.test(line) || /\*\/\s*\}?$/.test(line)
    if (!comment) return false
    if (reason.test(line)) return true
  }
  return false
}

/** The components checked: frontend/src's TSX, tests and stories aside. */
function sources(root) {
  const files = execFileSync('git', ['ls-files', 'frontend/src/*.tsx', 'frontend/src/**/*.tsx'], { cwd: root, encoding: 'utf8' })
  return [...new Set(files.split('\n'))].filter(
    (f) => f && !/(^|\/)__tests__\/|\.test\.tsx$|\.stories\.tsx$/.test(f),
  )
}

/** Every file's text under the capture's text folder, as one normalised string. */
function shotText(dir) {
  const parts = []
  const walk = (d) => {
    for (const name of readdirSync(d)) {
      const p = join(d, name)
      if (statSync(p).isDirectory()) walk(p)
      else if (name.endsWith('.txt')) parts.push(readFileSync(p, 'utf8'))
    }
  }
  walk(dir)
  if (!parts.length) throw new Error(`no shot text in ${dir}: run capture.mjs with --text`)
  return normal(parts.join('\n'))
}

/** The unshot strings: [{ file, line, text }], one per file and text. */
function unshot(root, corpus) {
  const ts = typescript(root)
  const found = []
  for (const file of sources(root)) {
    const seen = new Set()
    for (const s of strings(ts, file, readFileSync(join(root, file), 'utf8'))) {
      if (s.exempt || seen.has(s.text) || corpus.includes(s.text)) continue
      seen.add(s.text)
      found.push({ file, line: s.line, text: s.text })
    }
  }
  return found
}

const BEFORE = join(here, 'unshot-before.txt')

/** unshot-before.txt's entries, `<file>: <JSON string>` a line, as a set. */
function before(path = BEFORE) {
  return new Set(readFileSync(path, 'utf8').split('\n').filter((l) => l && !l.startsWith('#')))
}

const entry = (f) => `${f.file}: ${JSON.stringify(f.text)}`

/** New unshot strings (not in `listed`), and listed lines that are shot or gone now. */
export function compare(found, listed) {
  const now = new Set(found.map(entry))
  return { added: found.filter((f) => !listed.has(entry(f))), stale: [...listed].filter((l) => !now.has(l)) }
}

function main() {
  const opts = { root: resolve(here, '../..'), text: null, strings: false }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--strings') opts.strings = true
    else if (argv[i] === '--text' || argv[i] === '--root') opts[argv[i].slice(2)] = argv[++i]
    else throw new Error(`unknown option ${argv[i]}`)
  }
  if (opts.strings) {
    const ts = typescript(opts.root)
    for (const file of sources(opts.root))
      for (const s of strings(ts, file, readFileSync(join(opts.root, file), 'utf8')))
        console.log(`${file}:${s.line}${s.exempt ? ' (exempt)' : ''} [${s.from}]: ${s.text}`)
    return
  }
  if (!opts.text) throw new Error('--text <dir>: the text capture.mjs saved')
  const { added, stale } = compare(unshot(opts.root, shotText(opts.text)), before())
  for (const f of added) console.log(`${f.file}:${f.line}: no screenshot shows ${JSON.stringify(f.text)}`)
  for (const l of stale) console.log(`scripts/screenshots/unshot-before.txt: a screenshot shows it now, or it's gone: delete the line ${l}`)
  if (added.length || stale.length) process.exitCode = 1
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main()
