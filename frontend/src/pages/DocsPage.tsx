import { CheckIcon, CopyIcon, FileTextIcon, ListIcon } from '@phosphor-icons/react'
import { useState } from 'react'
import { ThemeToggle } from '../components/ThemeToggle'
import { Logo } from '../components/Logo'
import { docsMarkdownPath, docsPath } from '../docs/nav'
import { SignInButton } from './Landing'
import { SiteFooter } from '../components/SiteFooter'
import { SiteMenu } from '../components/SiteMenu'

export type DocsNavSection = { title: string; pages: { slug: string; title: string }[] }

export type DocsPageData = {
  slug: string
  title: string
  description: string
  /** The page's HTML, rendered from its Markdown at build time (our own files, not user input). */
  html: string
  /** The docs sidebar; empty for a page outside the docs (the privacy policy, the terms), shown without one. */
  nav: DocsNavSection[]
  /** The page's Markdown copy, when it isn't the docs' `/docs/<slug>.md`. */
  markdown?: string
  /** A blog post's date and author (HTML from scripts/blog.mjs), on the row under the title beside the buttons. */
  meta?: string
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
function CopyPage({ href }: { href: string }) {
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    try {
      const text = await (await fetch(href)).text()
      await navigator.clipboard.writeText(text)
      setCopied(true)
      setTimeout(() => setCopied(false), 2000)
    } catch {
      window.location.href = href
    }
  }
  return (
    <button type="button" className="btn btn-sm" onClick={copy}>
      {copied ? <CheckIcon size={15} aria-hidden /> : <CopyIcon size={15} aria-hidden />}
      {copied ? 'Copied' : 'Copy page'}
    </button>
  )
}

/** The docs header's links, in the header on wide screens and in the menu on phones. */
function DocsLinks({ current }: { current: string }) {
  return (
    <>
      <a href="/docs/" aria-current={current === 'index' ? 'page' : undefined}>
        Docs
      </a>
      <a href="/docs/agents/">Agents</a>
      <a href="/#pricing">Pricing</a>
      <a href="/llms.txt">llms.txt</a>
    </>
  )
}

export function DocsPage({ page }: { page: DocsPageData }) {
  const current = page.nav.flatMap((s) => s.pages).find((p) => p.slug === page.slug)
  const markdown = page.markdown ?? docsMarkdownPath(page.slug)
  const actions = (
    <div className="docs-actions">
      <a className="btn btn-sm" href={markdown}>
        <FileTextIcon size={15} aria-hidden /> View as Markdown
      </a>
      <CopyPage href={markdown} />
    </div>
  )
  const standalone = page.nav.length === 0
  return (
    <div className="landing docs">
      <header className="lp-nav">
        <div className="lp-wrap lp-nav-inner">
          <Logo plain />
          <nav className="lp-links" aria-label="Site">
            <DocsLinks current={page.slug} />
          </nav>
          <div className="lp-nav-end">
            <ThemeToggle />
            <SignInButton fallback="/#start" />
            <SiteMenu>
              <DocsLinks current={page.slug} />
            </SiteMenu>
          </div>
        </div>
      </header>
      <div
        className={
          standalone
            ? // The screenshots gallery uses the page's width; other pages outside the docs keep a reading column.
              `lp-wrap docs-layout docs-layout-single${page.slug === 'screenshots' ? ' docs-layout-wide' : ''}`
            : 'lp-wrap docs-layout'
        }
      >
        {!standalone && (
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
        )}
        <main className="docs-main">
          <article className="docs-content">
            {/* A blog post has its title on a row of its own, then its date and author beside the buttons. Every other
                page has the buttons on the title row. */}
            {page.meta ? (
              <header className="docs-head docs-head-post">
                <h1>{page.title}</h1>
                <div className="docs-head-row">
                  <p className="blog-meta" dangerouslySetInnerHTML={{ __html: page.meta }} />
                  {actions}
                </div>
              </header>
            ) : (
              <header className="docs-head">
                <h1>{page.title}</h1>
                {actions}
              </header>
            )}
            <div dangerouslySetInnerHTML={{ __html: page.html }} />
          </article>
        </main>
      </div>
      <SiteFooter />
    </div>
  )
}
