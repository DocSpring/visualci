import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import type { BuildDetail } from '../api/types'
import { StagedNotice } from '../local/LocalBuild'

// visualci review's notice after approving: what's staged, in words that agree with how many files.
describe('the staged notice', () => {
  afterEach(cleanup)
  const build = (staged: string[]) => ({ local: { staged, references: 'screenshots/' } }) as unknown as BuildDetail

  it('says "it" for one file and "them" for more', () => {
    render(<StagedNotice build={build(['screenshots/home.png'])} />)
    expect(screen.getByRole('status').textContent).toMatch(/^Staged 1 file in screenshots\/\. Commit it with your change\./)
    cleanup()
    render(<StagedNotice build={build(['screenshots/home.png', 'screenshots/invoice.pdf'])} />)
    expect(screen.getByRole('status').textContent).toMatch(/^Staged 2 files in screenshots\/\. Commit them with your change\./)
  })

  it('shows the commit command beside its Copy button', () => {
    render(<StagedNotice build={build(['screenshots/home.png'])} />)
    expect(screen.getByText('git commit -m "Update visual references"').tagName).toBe('CODE')
    expect(screen.getByRole('button', { name: 'Copy git commit -m "Update visual references"' })).toBeTruthy()
  })

  it('shows nothing before anything is staged', () => {
    const { container } = render(<StagedNotice build={build([])} />)
    expect(container.textContent).toBe('')
  })
})
