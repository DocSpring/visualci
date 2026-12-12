import type { AnchorHTMLAttributes, ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { render } from '@testing-library/react'

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children, params }: AnchorHTMLAttributes<HTMLAnchorElement> & { children: ReactNode; params: { number: number } }) => (
    <a href={`/builds/${params.number}`}>{children}</a>
  ),
}))

const { BuildWarning } = await import('../components/BuildWarning')

describe("a build's warning", () => {
  it('links the build it names, and says why a build is left out of the history', () => {
    const text = "Build #15 isn't in this commit's history: its unreviewed change isn't shown. Re-run the suite or approve."
    const { container } = render(<BuildWarning org="acme" project="web" text={text} />)
    const link = container.querySelector('a')
    expect(link?.textContent).toBe('Build #15')
    expect(link?.getAttribute('href')).toBe('/builds/15')
    expect(container.textContent).toContain("isn't in this commit's history: its unreviewed change isn't shown.")
    expect(container.querySelector('.help')).not.toBeNull()
  })

  it('lists untitled gallery screenshots on one line, with a (?) saying how to title them', () => {
    for (const text of ['5 gallery screenshots have no title: home, about, pricing +2 more', '1 gallery screenshot has no title: home']) {
      const { container } = render(<BuildWarning org="acme" project="web" text={text} />)
      expect(container.querySelector('.notice > span')?.textContent).toBe(text)
      expect(container.querySelector('.help [aria-label="How do I title them?"]')).not.toBeNull()
    }
  })

  it('shows any other warning as it is, with no (?)', () => {
    const text = 'Tests skipped: build #4 compared under this visualci.yml.'
    const { container } = render(<BuildWarning org="acme" project="web" text={text} />)
    expect(container.textContent).toBe(text)
    // Every warning is the amber notice, with its sign
    expect(container.querySelector('.notice')?.getAttribute('data-tone')).toBe('changed')
    expect(container.querySelector('.notice-warning-icon')).not.toBeNull()
    expect(container.querySelector('a')).toBeNull()
    expect(container.querySelector('.help')).toBeNull()
  })
})
