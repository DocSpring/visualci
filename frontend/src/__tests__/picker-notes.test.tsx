import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { PickerNotes } from '../components/PickerNotes'
import type { RepositoryPicker } from '../api/types'

// The picker says what its list leaves out: an account the last GitHub sign-in listed only in part, and a search that
// couldn't reach GitHub.
const acme = { installation_id: '1', account_login: 'acme', settings_url: 'https://github.com/organizations/acme/settings/installations/1', listed: 1000, total: 4210, selected: false }
const small = { installation_id: '2', account_login: 'small', settings_url: 'https://github.com/settings/installations/2', listed: 12, total: 12, selected: false }
const picker = (over: Partial<Pick<RepositoryPicker, 'installations' | 'query' | 'search'>> = {}) => ({
  installations: [acme, small],
  query: '',
  search: 'local' as const,
  ...over,
})

describe('the picker notes', () => {
  afterEach(cleanup)
  it('names an account listed only in part, and only that one', () => {
    const { container } = render(<PickerNotes picker={picker()} signIn="/auth/github" />)
    expect(container.textContent).toBe('Showing the first 1,000 of 4,210 on acme; search finds the rest.')
  })
  it('leaves out an account the tab filter hides', () => {
    const { container } = render(<PickerNotes picker={picker()} installation="2" signIn="/auth/github" />)
    expect(container.textContent).toBe('')
  })
  it('says nothing when every account was listed in full', () => {
    const { container } = render(<PickerNotes picker={picker({ installations: [small] })} signIn="/auth/github" />)
    expect(container.innerHTML).toBe('')
  })
  it('says when searches are rate limited', () => {
    const { getByRole } = render(<PickerNotes picker={picker({ installations: [small], query: 'api', search: 'rate_limited' })} signIn="/auth/github" />)
    expect(getByRole('status').textContent).toContain('Too many searches, try again in a minute')
  })
  it('offers a fresh sign-in when the search needs one', () => {
    const { getByRole } = render(<PickerNotes picker={picker({ installations: [small], query: 'api', search: 'sign_in_again' })} signIn="/auth/github?x" />)
    const link = getByRole('link', { name: 'Sign in with GitHub again to search' })
    expect(link.getAttribute('href')).toBe('/auth/github?x')
  })
})
