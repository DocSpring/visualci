import { afterEach, describe, expect, it } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { TrustedBy } from '../components/TrustedBy'
import { formatStars } from '../lib/trustedBy'
import list from '../../content/trusted-by.json'

/** The logos the site serves, by file name. */
const logos = Object.keys(import.meta.glob('../../public/trusted-by/*', { query: '?url' })).map((path) => path.split('/').pop())

describe('formatStars', () => {
  it('shows a count only from 1,000, rounded to one decimal', () => {
    expect(formatStars(null)).toBeNull()
    expect(formatStars(999)).toBeNull()
    expect(formatStars(1000)).toBe('1k')
    expect(formatStars(4094)).toBe('4.1k')
    expect(formatStars(12_345)).toBe('12.3k')
    expect(formatStars(123_456)).toBe('123k')
    expect(formatStars(1_234_567)).toBe('1.2M')
  })
})

describe('the Used in CI by list', () => {
  it('names each project with an https link, a GitHub repository when it has one, and a logo the site serves', () => {
    for (const p of list as { name: string; url: string; repository?: string; logo?: string }[]) {
      expect(p.name).toBeTruthy()
      expect(p.url).toMatch(/^https:\/\//)
      if (p.repository) expect(p.repository).toMatch(/^https:\/\/github\.com\/[^/]+\/[^/]+$/)
      if (p.logo) expect(logos).toContain(p.logo)
    }
  })
})

describe('TrustedBy', () => {
  afterEach(() => sessionStorage.clear())

  it('renders nothing while the list holds only our own projects', () => {
    const { container } = render(<TrustedBy />)
    expect(container.innerHTML).toBe('')
  })

  it('shows each project, its logo and a star count from 1,000', async () => {
    sessionStorage.setItem(
      'vci-trusted-by-preview',
      JSON.stringify([
        { name: 'DocSpring', url: 'https://docspring.com', logo: 'docspring.svg', stars: null },
        { name: 'Example adopter', url: 'https://example.com', logo: null, stars: 12_345 },
      ]),
    )
    await act(async () => {
      render(<TrustedBy />)
    })
    expect(screen.getByRole('link', { name: 'DocSpring' }).getAttribute('href')).toBe('https://docspring.com')
    expect(screen.getByText('12.3k stars')).toBeTruthy()
    expect(screen.queryByText(/stars/, { selector: 'li:first-child span' })).toBeNull()
  })
})
