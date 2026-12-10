import type { ReactNode } from 'react'
import { Link } from '@tanstack/react-router'

/** The head of an Add repositories page (GitHub's picker, GitLab's URL): back to the organization, the title, and what
 * this step asks for (none when the page's own card says it). */
export function PickerHead({ org, orgName, title, children }: { org: string; orgName: string; title: string; children?: ReactNode }) {
  return (
    <div className="page-head">
      <div>
        <p className="picker-back">
          <Link to="/$org" params={{ org }}>
            {orgName}
          </Link>
        </p>
        <h1>{title}</h1>
        {children && <p className="muted">{children}</p>}
      </div>
    </div>
  )
}
