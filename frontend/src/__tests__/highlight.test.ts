// @vitest-environment node
// Build-time syntax highlighting of the docs' code blocks (scripts/highlight.mjs)
import { describe, expect, it } from 'vitest'
import { highlight, languageOf } from '../../scripts/highlight.mjs'

describe('highlight', () => {
  it('colours a block by its fence language, with short classes', () => {
    const html = highlight("gem 'visualci', group: :test", 'ruby')
    expect(html).toContain('<pre><code class="language-ruby">')
    expect(html).toMatch(/<span class="tk-string(-expression)?">'visualci'<\/span>/)
    expect(html).not.toContain('style=')
  })

  it('escapes the code', () => {
    expect(highlight('<b>&</b>', 'html')).not.toContain('<b>')
    expect(highlight('<b>&</b>', 'text')).toBe('<pre><code>&lt;b&gt;&amp;&lt;/b&gt;</code></pre>\n')
  })

  it('reads aliases, and refuses a language it does not know', () => {
    expect(languageOf('django')).toBe('jinja')
    expect(languageOf('visualci-gallery')).toBe('yaml')
    expect(languageOf('yaml title="visualci.yml"')).toBe('yaml')
    expect(languageOf('')).toBeNull()
    expect(() => languageOf('cobol')).toThrow(/add it to scripts\/highlight.mjs/)
  })
})
