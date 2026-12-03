import Markdown, { type Components } from 'react-markdown'

/** The Markdown a comment may use: paragraphs, emphasis, code, lists, quotes and links. Anything else (headings,
 * images, tables, raw HTML) shows as its text, so nothing in a comment can run or load. */
const ALLOWED = ['p', 'br', 'em', 'strong', 'del', 'code', 'pre', 'a', 'ul', 'ol', 'li', 'blockquote']

/** Only web links: no javascript:, data:, mailto: or relative URLs. */
export function safeHref(url: string): string | null {
  try {
    const u = new URL(url)
    return u.protocol === 'https:' || u.protocol === 'http:' ? u.href : null
  } catch {
    return null
  }
}

const components: Components = {
  a: ({ href, children }) =>
    href ? (
      <a href={href} rel="nofollow noopener noreferrer" target="_blank">
        {children}
      </a>
    ) : (
      <span>{children}</span>
    ),
}

/** A comment's Markdown as React elements. react-markdown never sets HTML directly and leaves raw HTML out; this
 * narrows it to `ALLOWED` and to web links. */
export function CommentMarkdown({ text }: { text: string }) {
  return (
    <Markdown
      allowedElements={ALLOWED}
      unwrapDisallowed
      skipHtml
      urlTransform={(url, key) => (key === 'href' ? safeHref(url) : null) ?? ''}
      components={components}
    >
      {text}
    </Markdown>
  )
}
