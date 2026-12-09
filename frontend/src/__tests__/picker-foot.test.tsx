import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { PickerFoot } from '../components/PickerFoot'

// A refresh from GitHub is a round trip through GitHub's sign-in: the foot keeps the count before it leaves, and on the
// way back says when nothing new was listed.
const chosen = { installation_id: '3', account_login: 'katherine', settings_url: 'https://github.com/settings/installations/3', listed: 1, total: 1, selected: true }
const foot = (listed: number) => (
  <PickerFoot org="katherine" installations={[{ ...chosen, listed }]} inView={{ ...chosen, listed }} refresh="/auth/github?return_to=%2Fkatherine%2Frepositories" />
)

describe('the picker foot', () => {
  afterEach(() => {
    cleanup()
    sessionStorage.clear()
  })
  it('says an installation covers only the repositories chosen on GitHub, with the way to choose more', () => {
    render(foot(1))
    expect(screen.getByText(/VisualCI sees only the repositories you chose on katherine/)).toBeTruthy()
    expect(screen.getByRole('link', { name: 'Add more on GitHub' }).getAttribute('href')).toBe(chosen.settings_url)
    expect(screen.queryByText('No new repositories.')).toBeNull()
  })
  it('says "No new repositories." after a refresh that listed nothing new, once', () => {
    render(foot(1))
    fireEvent.click(screen.getByRole('link', { name: 'refresh' }))
    cleanup()
    render(foot(1))
    expect(screen.getByText('No new repositories.')).toBeTruthy()
    cleanup()
    render(foot(1))
    expect(screen.queryByText('No new repositories.')).toBeNull()
  })
  it('says nothing after a refresh that listed a new one', () => {
    render(foot(1))
    fireEvent.click(screen.getByRole('link', { name: 'refresh' }))
    cleanup()
    render(foot(2))
    expect(screen.queryByText('No new repositories.')).toBeNull()
  })
})
