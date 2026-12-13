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
//   node unshot.mjs --text <capture's text dir> [--root <repo>]      lists the unshot strings, exit 1 when there are any
//   node unshot.mjs --strings [--root <repo>]                         lists every string it checks
//
// Tests: unshot.test.mjs.
import { execFileSync } from 'node:child_process'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))

// Props whose value a person reads on the screen. `title` only on our components (Tooltip, Dialog, Card): on an HTML
// element it's the browser's hover hint, which no screenshot can show.
const SHOWN_PROPS = new Set(['label', 'placeholder', 'description', 'heading', 'subtitle', 'hint', 'caption', 'message'])
const COMPONENT_PROPS = new Set(['title'])

/** TypeScript's parser, from the frontend's dependencies. */
export function typescript(root) {
  return createRequire(join(root, 'frontend', 'package.json'))('typescript')
}

/** A string as a reader sees it: entities decoded, quotes straightened, spaces collapsed, lower case (CSS cases text). */
export function normal(text) {
  return text
    .replace(/&nbsp;| /g, ' ')
    .replace(/&apos;|&#39;|[‘’]/g, "'")
    .replace(/&quot;|[“”]/g, '"')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&hellip;|…/g, '...')
    .replace(/&mdash;/g, '—')
    .replace(/&ndash;/g, '–')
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
  const add = (node, text) => {
    if (!worth(text)) return
    const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line
    out.push({ text: normal(text), line: line + 1, exempt: exempt(lines, line) })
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
      if (SHOWN_PROPS.has(name) || (component && COMPONENT_PROPS.has(name))) {
        const init = node.initializer
        if (init && ts.isStringLiteral(init)) add(init, init.text)
        else if (init && ts.isJsxExpression(init)) fromExpression(init.expression)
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
export function sources(root) {
  const files = execFileSync('git', ['ls-files', 'frontend/src/*.tsx', 'frontend/src/**/*.tsx'], { cwd: root, encoding: 'utf8' })
  return [...new Set(files.split('\n'))].filter(
    (f) => f && !/(^|\/)__tests__\/|\.test\.tsx$|\.stories\.tsx$/.test(f),
  )
}

/** Every file's text under the capture's text folder, as one normalised string. */
export function shotText(dir) {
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
export function unshot(root, corpus) {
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
        console.log(`${file}:${s.line}${s.exempt ? ' (exempt)' : ''}: ${s.text}`)
    return
  }
  if (!opts.text) throw new Error('--text <dir>: the text capture.mjs saved')
  const found = unshot(opts.root, shotText(opts.text))
  for (const f of found) console.log(`${relative(opts.root, join(opts.root, f.file))}:${f.line}: ${JSON.stringify(f.text)}`)
  if (found.length) {
    console.error(
      `\n${found.length} string(s) in frontend/src no screenshot shows. Add a shot of each state (scripts/screenshots/pages.mjs), ` +
        `or put a comment with the reason on the line or just above it: {/* unshot: <why no shot can show it> */}`,
    )
    process.exitCode = 1
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main()
