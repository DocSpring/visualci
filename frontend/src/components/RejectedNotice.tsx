import type { Rejected } from '../api/hint-types'
import { Help } from './Tooltip'

/** How to clear a rejection, label and value: "Rejected: push a fix, or re-run the capture if it was flaky", with the
 * whole explanation in its (?) (sc-10003). */
export function RejectedNotice({ rejected }: { rejected: Rejected }) {
  const at = rejected.short.indexOf(': ')
  return (
    <p className="notice rejected-notice" data-tone="removed">
      <strong>{rejected.short.slice(0, at + 1)}</strong>
      <span>
        {rejected.short.slice(at + 2)} <Help label="How do I clear it?">{rejected.full}</Help>
      </span>
    </p>
  )
}
