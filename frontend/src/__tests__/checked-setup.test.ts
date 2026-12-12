import { captureMessage } from '@sentry/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { checkedOrg, checkedSetup } from '../api/setup'
import type { Org, Setup } from '../api/types'

const setup = {
  steps: [],
  next: null,
  complete: false,
  shown: true,
  install_url: 'https://app.visualci.test/github/install',
  installations: [],
  github_sync: 'done',
} as unknown as Setup

vi.mock('@sentry/react', () => ({ captureMessage: vi.fn() }))

afterEach(() => vi.mocked(captureMessage).mockClear())

describe('checkedSetup', () => {
  it('reads an answer without github as none set up, and reports it as a warning', async () => {
    const checked = checkedSetup(setup, 'acme')
    expect(checked.github).toEqual([])
    expect(checked.install_url).toBe(setup.install_url)
    // Sentry is loaded when it reports, so the report comes a moment later
    await vi.waitFor(() =>
      expect(captureMessage).toHaveBeenCalledWith(
        'setup.github missing from an organization answer',
        expect.objectContaining({ level: 'warning', tags: { org: 'acme' } }),
      ),
    )
  })

  it('leaves a full answer as it is, and reports nothing', async () => {
    const full = { ...setup, github: [{ installation_id: '7', account_login: 'acme', result: null }] }
    expect(checkedSetup(full, 'acme')).toBe(full)
    await new Promise((r) => setTimeout(r, 50))
    expect(captureMessage).not.toHaveBeenCalled()
  })

  it('checks an organization answer by its slug', () => {
    const org = { slug: 'acme', setup } as unknown as Org
    expect(checkedOrg(org).setup.github).toEqual([])
  })
})
