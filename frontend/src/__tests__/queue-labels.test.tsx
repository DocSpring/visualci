import type { AnchorHTMLAttributes, ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { render } from '@testing-library/react'

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children }: AnchorHTMLAttributes<HTMLAnchorElement> & { children: ReactNode }) => <a href="#">{children}</a>,
}))

const { BranchName } = await import('../components/BranchName')
const { NotCarriedLabel } = await import('../components/NotCarriedLabel')

describe('merge queue builds', () => {
  it('show the queue and its pull request in place of the branch, with the branch on hover', () => {
    const branch = `gh-readonly-queue/main/pr-41-${'e'.repeat(40)}`
    const { container } = render(<BranchName branch={branch} queuedPr={41} />)
    expect(container.textContent).toBe('Merge queue41')
    expect(container.querySelector('[title]')?.getAttribute('title')).toBe(branch)
    expect(render(<BranchName branch="fix-footer" />).container.textContent).toBe('fix-footer')
  })

  it('give a plain branch its full name on hover, for a phone that cuts it short', () => {
    const { container } = render(<BranchName branch="checkout-redesign-two-settings-cards" />)
    expect(container.querySelector('[title]')?.getAttribute('title')).toBe('checkout-redesign-two-settings-cards')
    expect(render(<BranchName branch="" />).container.querySelector('[title]')).toBeNull()
  })

  it("say why a change didn't carry its approval, with the build its one link", () => {
    const label = "PR #41's approval didn't carry over: main changed this after build #4"
    const hint = { build: 4, pr_number: 41, reason: 'base' as const, label }
    const { container } = render(<NotCarriedLabel org="acme" project="web" hint={hint} />)
    expect(container.textContent).toBe(`${label}.`)
    expect(Array.from(container.querySelectorAll('a')).map((a) => a.textContent)).toEqual(['build #4'])
  })
})
