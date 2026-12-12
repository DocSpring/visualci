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

  it('explains each one-line warning in a (?), and links a build named in lower case', () => {
    const cases: [string, string][] = [
      ['Carries 1 unapproved change from build #20.', 'What does it carry?'],
      ['Carries 3 unapproved changes from build #20.', 'What does it carry?'],
      ["Waits for a review: build #20 hadn't finished after 5 minutes.", 'Why does it wait?'],
      ["Waits for a review: build #9 of feature hadn't finished, so build #8 stands in for it.", 'Why does it wait?'],
      ['Finalized by build #21, a rerun that sent nothing.', 'What happened?'],
      ['2 changes from build #9 of feature, merged at this commit.', 'Where are they from?'],
      ["The gallery is off, so the screenshots visualci.yml publishes aren't public.", 'How do I publish them?'],
      ['visualci.yml no longer validates: threshold must be between 0 and 1.', 'What does this mean?'],
      ['The ignore rule for "nowhere*" matched no snapshot.', 'Why not?'],
      ["visualci.yml's ci_mode: review is looser than the project's strict, so strict applies.", 'Why?'],
    ]
    for (const [text, label] of cases) {
      const { container } = render(<BuildWarning org="acme" project="web" text={text} />)
      expect(container.querySelector('.notice > span')?.textContent).toBe(text)
      expect(container.querySelector(`.help [aria-label="${label}"]`), text).not.toBeNull()
    }
    const { container } = render(<BuildWarning org="acme" project="web" text="Carries 1 unapproved change from build #20." />)
    expect(container.querySelector('a')?.getAttribute('href')).toBe('/builds/20')
  })

  it('shows any other warning as it is, its build linked, with no (?)', () => {
    const text = 'Tests skipped: build #4 compared under this visualci.yml.'
    const { container } = render(<BuildWarning org="acme" project="web" text={text} />)
    expect(container.textContent).toBe(text)
    // Every warning is the amber notice, with its sign
    expect(container.querySelector('.notice')?.getAttribute('data-tone')).toBe('changed')
    expect(container.querySelector('.notice-warning-icon')).not.toBeNull()
    expect(container.querySelector('a')?.getAttribute('href')).toBe('/builds/4')
    expect(container.querySelector('.help')).toBeNull()
  })
})
