// Syntax highlighting for the code blocks prerender.mjs draws from Markdown (the docs, the blog, the changelog and the
// pages outside the docs), at build time: no script runs in the browser. Shiki reads each block with VS Code's
// grammars; each token becomes a short class (`tk-keyword`, `tk-string`) that responsive-docs.css colours from the
// `--color-code-*` tokens in tokens.css, so the colours follow DESIGN.md's palette in both themes, and the HTML stays
// small (no inline style on every token).
import { createCssVariablesTheme, createHighlighter } from 'shiki'

/** The theme's token colours are `var(--shiki-<kind>)`: the kind becomes the token's class. */
const theme = createCssVariablesTheme({ name: 'visualci', variablePrefix: '--shiki-' })

/** Every language a code block in content/ names, as Shiki knows it. */
const LANGUAGES = [
  'astro', 'console', 'css', 'erb', 'groovy', 'html', 'jinja', 'js', 'json', 'kotlin', 'markdown', 'mdx', 'python',
  'ruby', 'rust', 'sh', 'swift', 'toml', 'ts', 'tsx', 'yaml',
]

/** Fence names Shiki has no grammar for, read with the nearest one it has. */
const ALIASES = {
  md: 'markdown',
  shell: 'sh',
  bash: 'sh',
  yml: 'yaml',
  django: 'jinja',
  // Hugo's templates: HTML with `{{ }}`, which HTML's grammar reads as text
  'go-html-template': 'html',
  // visualci-gallery and visualci-screenshot blocks are the plugins' YAML
  'visualci-gallery': 'yaml',
  'visualci-screenshot': 'yaml',
}

/** Fences shown as plain text on purpose. */
const PLAIN = new Set(['', 'text', 'txt', 'gitignore', 'plain'])

const highlighter = await createHighlighter({ themes: [theme], langs: LANGUAGES })

const escape = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/** The language Shiki reads a fence's code as, or null to show it as plain text. Throws for a fence name nothing
 * knows, so a new language in the docs is added here rather than shown uncoloured. */
export function languageOf(fence) {
  const name = (fence || '').trim().split(/\s+/)[0].toLowerCase()
  if (PLAIN.has(name)) return null
  const lang = ALIASES[name] ?? name
  if (!LANGUAGES.includes(lang)) {
    throw new Error(`code block language "${name}": add it to scripts/highlight.mjs (LANGUAGES, ALIASES or PLAIN)`)
  }
  return lang
}

/** A token's class from its colour, `var(--shiki-token-keyword)` → `tk-keyword`; none for the default ink. */
const classOf = (color) => {
  const kind = /^var\(--shiki-(?:token-)?([a-z-]+)\)$/.exec(color || '')?.[1]
  return kind && kind !== 'foreground' ? `tk-${kind}` : null
}

/** A fenced code block as `<pre>` HTML, its tokens in classes. */
export function highlight(code, fence) {
  const lang = languageOf(fence)
  const attr = lang ? ` class="language-${lang}"` : ''
  if (!lang) return `<pre><code${attr}>${escape(code)}</code></pre>\n`
  const { tokens } = highlighter.codeToTokens(code, { lang, theme: 'visualci' })
  const lines = tokens.map((line) =>
    line
      .map((t) => {
        const cls = classOf(t.color)
        return cls ? `<span class="${cls}">${escape(t.content)}</span>` : escape(t.content)
      })
      .join(''),
  )
  return `<pre><code${attr}>${lines.join('\n')}</code></pre>\n`
}
