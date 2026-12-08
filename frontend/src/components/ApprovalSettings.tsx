import type { ApproversMode } from '../api/types'
import { siteUrl } from '../lib/hosts'
import { Field, Help } from './ui'
import './approval-settings.css'

const modes: { value: ApproversMode; title: string; body: string }[] = [
  {
    value: 'except',
    title: 'Everyone with Write',
    body: 'Every member with Write or Admin approves, except the people you name (admins included): they read and comment on this project.',
  },
  {
    value: 'only',
    title: 'Only approvers',
    body: 'Only the people and GitHub teams you name approve, admins included. Everyone else reads and comments until you add them.',
  },
]

/** Who approves in a project (sc-10232): one of two modes, each with its own list, and whether CI's token approves.
 * The lists apply to admins too; only admins change them. Lists hold logins, one per line, and GitHub teams as @org/team. */
export function ApprovalSettings({
  mode,
  cantApprove,
  approvers,
  tokensCanApprove,
  canEdit,
  onChange,
}: {
  mode: ApproversMode
  cantApprove: string
  approvers: string
  tokensCanApprove: boolean
  canEdit: boolean
  onChange: (change: { approvers_mode?: ApproversMode; cant_approve_text?: string; approvers_text?: string; tokens_can_approve?: boolean }) => void
}) {
  return (
    <fieldset className="settings-group" disabled={!canEdit}>
      <legend className="legend-with-link">
        <span>
          Who can approve{' '}
          <Help label="About who can approve">
            Approving, rejecting, accepting a variant and ignoring a change. The lists apply to admins too (GitHub's
            Maintain makes an admin); only admins change them, and they can't leave the project with nobody to approve.
            Each change is recorded, and whoever it affects gets an email.
          </Help>
        </span>
        <a href={siteUrl('/docs/reference/access/')}>Roles and permissions</a>
      </legend>
      <div className="radio-cards" role="radiogroup" aria-label="Who can approve">
        {modes.map((m) => (
          <label key={m.value} className="radio-card" data-checked={mode === m.value || undefined}>
            <input
              type="radio"
              name="approvers_mode"
              value={m.value}
              checked={mode === m.value}
              onChange={() => onChange({ approvers_mode: m.value })}
            />
            <strong>
              {m.title} <Help label={`About ${m.title}`}>{m.body}</Help>
            </strong>
          </label>
        ))}
      </div>
      {mode === 'except' ? (
        <Field label="Can't approve" htmlFor="s-cant-approve" hint="GitHub or GitLab logins of members or admins, one per line.">
          <textarea
            id="s-cant-approve"
            className="input mono"
            rows={3}
            spellCheck={false}
            placeholder="new-maintainer"
            value={cantApprove}
            onChange={(e) => onChange({ cant_approve_text: e.target.value })}
          />
        </Field>
      ) : (
        <Field
          label="Approvers"
          htmlFor="s-approvers"
          hint="Logins of members, and GitHub teams as @org/team, one per line."
        >
          <textarea
            id="s-approvers"
            className="input mono"
            rows={3}
            spellCheck={false}
            placeholder={'alice\n@acme/visual-reviewers'}
            value={approvers}
            onChange={(e) => onChange({ approvers_text: e.target.value })}
          />
        </Field>
      )}
      <label className="check">
        <input
          type="checkbox"
          checked={tokensCanApprove}
          onChange={(e) => onChange({ tokens_can_approve: e.target.checked })}
        />
        <span>
          <strong>
            CI token can approve{' '}
            <Help label="About approving with the project token">
              Off by default: a project token uploads builds, rejects changes and comments, and people approve, in the
              web app or with their own token. Turn it on to let an agent in CI approve with the project token.
            </Help>
          </strong>
        </span>
      </label>
    </fieldset>
  )
}
