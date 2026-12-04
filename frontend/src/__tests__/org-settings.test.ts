import { describe, expect, it } from 'vitest'
import type { Member } from '../api/types'
import { githubManageUrl, leaveRefusal, parseThreshold } from '../lib/orgSettings'

const member = (role: Member['role']): Member => ({
  id: role + Math.random(),
  name: role,
  email: '',
  avatar_url: null,
  login: null,
  identities: [],
  role,
  source: 'invite',
  synced_at: null,
  since: '2026-12-01T00:00:00Z',
})

describe('organization settings', () => {
  it('links an installation to where GitHub manages it', () => {
    expect(githubManageUrl({ installation_id: '42', account_login: 'acme', account_type: 'Organization' })).toBe(
      'https://github.com/organizations/acme/settings/installations/42',
    )
    expect(githubManageUrl({ installation_id: '7', account_login: 'ada', account_type: 'User' })).toBe(
      'https://github.com/settings/installations/7',
    )
  })

  it('says why someone can’t leave', () => {
    const base = { personal: false, source: 'invite' as const, role: 'member' as const, members: [member('admin'), member('member')] }
    expect(leaveRefusal(base)).toBeNull()
    expect(leaveRefusal({ ...base, personal: true })).toMatch(/your own/)
    expect(leaveRefusal({ ...base, source: 'github' })).toMatch(/GitHub/)
    expect(leaveRefusal({ ...base, role: 'admin' })).toMatch(/someone else an admin/)
    expect(leaveRefusal({ ...base, role: 'admin', members: [member('admin'), member('admin')] })).toBeNull()
  })

  it('reads a threshold from 0 to 1', () => {
    expect(parseThreshold('0')).toBe(0)
    expect(parseThreshold('0.25')).toBe(0.25)
    for (const bad of ['', ' ', '1.5', '-0.1', 'abc']) expect(parseThreshold(bad), bad).toBeNull()
  })
})
