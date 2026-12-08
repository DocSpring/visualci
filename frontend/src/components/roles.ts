import type { Role } from '../api/types'

/** The organization roles, one string each, as every screen shows them: the members table, the invite form, the
 * organizations list and the organization page. `body` says what the role can do, under it in the role lists. */
export const ROLES: { value: Role; label: string; body: string }[] = [
  { value: 'admin', label: 'Admin', body: 'Settings, projects, tokens, billing and members.' },
  { value: 'member', label: 'Member', body: 'Sends builds, reviews and approves.' },
  { value: 'read', label: 'Read', body: 'Sees builds and snapshots; changes nothing.' },
]

/** The role lists' options: each role with what it can do. */
export const ROLE_OPTIONS = ROLES.map((r) => ({ value: r.value, label: r.label, description: r.body }))

export const roleLabel = (role: Role) => ROLES.find((r) => r.value === role)?.label ?? role
