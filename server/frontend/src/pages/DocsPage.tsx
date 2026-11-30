import { CheckIcon, CopyIcon, FileTextIcon, ListIcon } from '@phosphor-icons/react'
import { useState } from 'react'
import { ThemeToggle } from '../components/AppShell'
import { Logo } from '../components/Logo'
import { docsMarkdownPath, docsPath } from '../docs/nav'
import { SignInButton } from './Landing'

export type DocsNavSection = { title: string; pages: { slug: string; title: string }[] }

export type DocsPageData = {
  slug: string
  title: string
  description: string
  /** The page's HTML, rendered from its Markdown at build time (our own files, not user input). */
  html: string
  nav: DocsNavSection[]
}

function Sidebar({ nav, slug }: { nav: DocsNavSection[]; slug: string }) {
  return (
    <nav className="docs-nav" aria-label="Docs">
      {nav.map((section) => (
        <div key={section.title} className="docs-nav-section">
          <p className="docs-nav-title">{section.title}</p>
          <ul>
            {section.pages.map((page) => (
              <li key={page.slug}>
                <a href={docsPath(page.slug)} aria-current={page.slug === slug ? 'page' : undefined}>
                  {page.title}
                </a>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </nav>
  )
}

/** Copies the page's Markdown (the same file agents read), for pasting into a coding agent's prompt. */
function CopyPage({ slug }: { slug: string }) {
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    try {
      const text = await (await fetch(docsMarkdownPath(slug))).text()
      await navigator.clipboard.writeText(text)
      setCopied(true)
      setTimeout(() => setCopied(false), 2000)
    } catch {
      window.location.href = docsMarkdownPath(slug)
    }
  }
  return (
    <button type="button" className="btn btn-sm" onClick={copy}>
      {copied ? <CheckIcon size={15} aria-hidden /> : <CopyIcon size={15} aria-hidden />}
      {copied ? 'Copied' : 'Copy page'}
    </button>
  )
}

export function DocsPage({ page }: { page: DocsPageData }) {
  const current = page.nav.flatMap((s) => s.pages).find((p) => p.slug === page.slug)
  return (
    <div className="landing docs">
      <header className="lp-nav">
        <div className="lp-wrap lp-nav-inner">
          <Logo plain />
          <nav className="lp-links" aria-label="Site">
            <a href="/docs/" aria-current={page.slug === 'index' ? 'page' : undefined}>
              Docs
            </a>
            <a href="/docs/agents/">Agents</a>
            <a href="/#pricing">Pricing</a>
            <a href="/llms.txt">llms.txt</a>
          </nav>
          <div className="lp-nav-end">
            <ThemeToggle />
            <SignInButton fallback="/#start" />
          </div>
        </div>
      </header>
      <div className="lp-wrap docs-layout">
        <aside className="docs-side">
          <details className="docs-menu">
            <summary>
              <ListIcon size={16} aria-hidden /> {current?.title ?? 'Docs'}
            </summary>
            <Sidebar nav={page.nav} slug={page.slug} />
          </details>
          <div className="docs-side-full">
            <Sidebar nav={page.nav} slug={page.slug} />
          </div>
        </aside>
        <main className="docs-main">
          <article className="docs-content">
            <div className="docs-head">
              <h1>{page.title}</h1>
              <div className="docs-actions">
                <a className="btn btn-sm" href={docsMarkdownPath(page.slug)}>
                  <FileTextIcon size={15} aria-hidden /> View as Markdown
                </a>
                <CopyPage slug={page.slug} />
              </div>
            </div>
            <div dangerouslySetInnerHTML={{ __html: page.html }} />
          </article>
        </main>
      </div>
      <footer className="lp-footer">
        <div className="lp-wrap lp-footer-inner">
          <Logo plain />
          <span>Visual and snapshot testing for AI agents.</span>
          <nav aria-label="Footer">
            <a href="/docs/">Docs</a>
            <a href="/llms.txt">llms.txt</a>
            <a href="/#pricing">Pricing</a>
          </nav>
        </div>
      </footer>
    </div>
  )
}
