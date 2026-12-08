import { isForge } from '../lib/forges'
import { useState } from 'react'
import { errorMessage } from '../api/client'
import { useInvite, useRemoveMember, useUpdateMember, useWithdrawInvitation } from '../api/hooks'
import type { Invitation, Member, MemberSource, Role } from '../api/types'
import { Avatar, Button, Help, Pill } from './ui'
import { fullDate, timeAgo } from '../lib/format'
import { Hint } from './Tooltip'

const ROLES: { value: Role; label: string; body: string }[] = [
  { value: 'admin', label: 'Admin', body: 'Settings, projects, tokens, billing and members.' },
  { value: 'member', label: 'Member', body: 'Sends builds, reviews and approves.' },
  { value: 'read', label: 'Read', body: 'Sees builds and snapshots; changes nothing.' },
]

const SOURCE: Record<MemberSource, string> = {
  github: 'GitHub',
  gitlab: 'GitLab',
  invite: 'Invited',
  staff: 'Added by support',
  created: 'Created the organization',
}

function sourceTitle(m: Member) {
  if (isForge(m.source)) {
    const checked = m.synced_at ? `, checked ${timeAgo(m.synced_at)}` : ''
    return `Follows their permission on the linked repositories${checked}`
  }
  return undefined
}

/** An organization's people: role and where each one's access came from, invitations, and (for admins) changes. */
export function Members({
  org,
  members,
  invitations,
  isAdmin,
}: {
  org: string
  members: Member[]
  invitations: Invitation[]
  isAdmin: boolean
}) {
  const update = useUpdateMember(org)
  const remove = useRemoveMember(org)
  const withdraw = useWithdrawInvitation(org)
  const [confirming, setConfirming] = useState<string | null>(null)
  const actionError = update.error ?? remove.error
  // An organization keeps at least one admin: the last one can't be demoted or removed here.
  const admins = members.filter((m) => m.role === 'admin').length

  return (
    <section>
      <div className="section-head">
        <h2>
          Members{' '}
          <Help>
            People with access to a linked repository on GitHub get it here too: admin or maintain makes an admin, write a
            member, read a read-only member. Invite anyone else by email or GitHub login.
          </Help>
        </h2>
      </div>

      {isAdmin && <InviteForm org={org} />}

      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Person</th>
              <th>Role</th>
              <th className="hide-sm">Access from</th>
              {isAdmin && (
                <th className="num">
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody>
            {members.map((m) => {
              const fromForge = isForge(m.source)
              const lastAdmin = m.role === 'admin' && admins === 1
              return (
                <tr key={m.id}>
                  <td>
                    <span className="member">
                      <Avatar name={m.name} url={m.avatar_url} size={22} />
                      <span>
                        <strong>{m.name}</strong>{' '}
                        <span className="muted">{m.login ? `@${m.login}` : m.email}</span>
                      </span>
                    </span>
                  </td>
                  <td>
                    {isAdmin && !fromForge && !lastAdmin ? (
                      <select
                        className="input input-short"
                        aria-label={`Role for ${m.name}`}
                        value={m.role}
                        disabled={update.isPending}
                        onChange={(e) => update.mutate({ id: m.id, role: e.target.value as Role })}
                      >
                        {ROLES.map((r) => (
                          <option key={r.value} value={r.value}>
                            {r.label}
                          </option>
                        ))}
                      </select>
                    ) : (
                      <Pill tone={m.role === 'admin' ? 'accent' : 'neutral'}>{m.role}</Pill>
                    )}
                  </td>
                  <td className="hide-sm muted">
                    <Hint content={sourceTitle(m) ?? `Since ${fullDate(m.since)}`}>{SOURCE[m.source] ?? m.source}</Hint>
                  </td>
                  {isAdmin && (
                    <td className="num">
                      {fromForge ? (
                        <Hint content="Their role follows their permission on the linked GitHub repository: change it there.">
                          <span className="muted">On GitHub</span>
                        </Hint>
                      ) : lastAdmin ? (
                        <Hint content="The organization needs an admin: make someone else an admin before changing or removing this one.">
                          <span className="muted">Only admin</span>
                        </Hint>
                      ) : confirming === m.id ? (
                        <span className="confirm">
                          <Button
                            size="sm"
                            variant="danger"
                            loading={remove.isPending}
                            onClick={() => remove.mutate(m.id, { onSettled: () => setConfirming(null) })}
                          >
                            Remove
                          </Button>
                          <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                            Keep
                          </Button>
                        </span>
                      ) : (
                        <Button size="sm" variant="ghost" onClick={() => setConfirming(m.id)}>
                          Remove
                        </Button>
                      )}
                    </td>
                  )}
                </tr>
              )
            })}
            {invitations.map((i) => (
              <tr key={i.id}>
                <td>
                  <span className="mono">{i.invitee}</span> <span className="muted">invited {timeAgo(i.created_at)}</span>
                </td>
                <td>
                  <Pill>{i.role}</Pill>
                </td>
                <td className="hide-sm muted">Joins at sign-in</td>
                {isAdmin && (
                  <td className="num">
                    <Button size="sm" variant="ghost" loading={withdraw.isPending} onClick={() => withdraw.mutate(i.id)}>
                      Withdraw
                    </Button>
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {actionError && <p className="field-error">{errorMessage(actionError)}</p>}
    </section>
  )
}

function InviteForm({ org }: { org: string }) {
  const invite = useInvite(org)
  const [invitee, setInvitee] = useState('')
  const [role, setRole] = useState<Role>('member')
  const [sent, setSent] = useState<string | null>(null)
  return (
    <div className="invite">
    <form
      className="input-row invite-row"
      onSubmit={(e) => {
        e.preventDefault()
        const who = invitee.trim()
        if (!who) return
        invite.mutate(
          { invitee: who, role },
          {
            onSuccess: () => {
              setSent(who)
              setInvitee('')
            },
          },
        )
      }}
    >
      <input
        className="input"
        aria-label="Email address or GitHub login"
        placeholder="Email address or GitHub login"
        value={invitee}
        onChange={(e) => {
          setSent(null)
          setInvitee(e.target.value)
        }}
      />
      <select className="input" aria-label="Role" value={role} onChange={(e) => setRole(e.target.value as Role)}>
        {ROLES.map((r) => (
          <option key={r.value} value={r.value} title={r.body}>
            {r.label}
          </option>
        ))}
      </select>
      <Button type="submit" variant="primary" loading={invite.isPending} disabled={!invitee.trim()}>
        Invite
      </Button>
    </form>
      {invite.error && <p className="field-error">{errorMessage(invite.error)}</p>}
      {sent && !invite.error && (
        <p className="hint" role="status">
          Invited {sent}. They join when they next sign in.
        </p>
      )}
    </div>
  )
}
