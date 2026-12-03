import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { CommentMarkdown, safeHref } from '../components/CommentMarkdown'

const html = (text: string) => render(<CommentMarkdown text={text} />).container.innerHTML

describe('comment Markdown', () => {
  it('renders the allowed subset', () => {
    const out = html('Hello *there* and **you**, `code` here.\n\n- one\n- two\n\n```\nlet x = 1\n```\n\n[docs](https://visualci.com/docs/)')
    expect(out).toContain('<em>there</em>')
    expect(out).toContain('<strong>you</strong>')
    expect(out).toContain('<code>code</code>')
    expect(out).toContain('<li>one</li>')
    expect(out).toContain('<pre><code>let x = 1\n</code></pre>')
    expect(out).toContain('<a href="https://visualci.com/docs/" rel="nofollow noopener noreferrer" target="_blank">docs</a>')
  })

  it('leaves every XSS payload inert', () => {
    const payloads = [
      '<script>alert(1)</script>',
      '<img src=x onerror=alert(1)>',
      '<a href="javascript:alert(1)">x</a>',
      '[click](javascript:alert(1))',
      '[click](JaVaScRiPt:alert(1))',
      '[data](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==)',
      '![img](https://evil.example/x.png)',
      '<iframe src="https://evil.example"></iframe>',
      '<svg onload=alert(1)>',
      '[x](vbscript:msgbox(1))',
      '<a href="https://ok.example" onclick="alert(1)">x</a>',
    ]
    for (const p of payloads) {
      const out = html(p)
      expect(out, p).not.toMatch(/<script|<img|<iframe|<svg|\son[a-z]+=|javascript:|vbscript:|data:/i)
    }
  })

  it('allows only web links', () => {
    expect(safeHref('https://a.example/x')).toBe('https://a.example/x')
    expect(safeHref('http://a.example')).toBe('http://a.example/')
    for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'mailto:a@b.c', '/relative', 'ftp://x']) {
      expect(safeHref(bad), bad).toBeNull()
    }
  })
})
