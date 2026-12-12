import { describe, expect, it } from 'vitest'
import type { SnapshotRow } from '../api/types'
import { withChangeGroups } from '../lib/changeGroups'

const row = (name: string, change_group: string | null = null) => ({ id: name, name, change_group }) as SnapshotRow

describe('a build’s change groups in its list', () => {
  const header = { id: 'aaaaaaaaaaaa', count: 3, unreviewed: 3 }

  it('put a group’s members together at its first member’s place', () => {
    const list = [row('a', header.id), row('x'), row('b', header.id), row('c', header.id), row('y')]
    const entries = withChangeGroups(list, [header])
    expect(entries.map((e) => ('group' in e ? `group ${e.members.map((m) => m.name).join('')}` : e.snapshot.name))).toEqual([
      'group abc',
      'x',
      'y',
    ])
    expect('group' in entries[0] && entries[0].group).toEqual(header)
  })

  it('show a lone member, or one of a group the build no longer has, as a snapshot', () => {
    const list = [row('a', header.id), row('z', 'bbbbbbbbbbbb')]
    expect(withChangeGroups(list, [header]).every((e) => 'snapshot' in e)).toBe(true)
    expect(withChangeGroups([row('a', header.id), row('b', header.id)], undefined).length).toBe(2)
  })
})
