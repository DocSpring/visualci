// An organization's two monthly quotas, as the dashboard's chip and the billing page show them: the plan's credits
// (private projects) and the open source pool (open source projects, used first). The server decides which apply
// (`usage.quotas`, domain/quotas.rs) and both pages show those, each named for the projects that draw on it.
import type { ReactNode } from 'react'
import { Link } from '@tanstack/react-router'
import type { Usage } from '../api/usage-types'
import { overrideLine, poolOnly, projectCount, quotaTitle, type Quota } from '../lib/credits'
import { n } from '../lib/format'
import { Tooltip } from './Tooltip'
import './quotas.css'

const used = (q: Quota, u: Usage) => (q === 'plan' ? u.credits_this_month : u.open_source.used)
const total = (q: Quota, u: Usage) => (q === 'plan' ? u.included_credits : u.open_source.pool)
const full = (q: Quota, u: Usage) => (q === 'plan' ? u.out_of_credits : u.open_source.used >= u.open_source.pool)

/** The dashboard's chip: one line per quota, linking to billing. Its tooltip is the server's sentence on which projects
 * draw on which (the MCP server's too). */
export function QuotaChip({ org, u }: { org: string; u: Usage }) {
  return (
    <Tooltip content={`${u.summary} Plan, usage and billing.`} side="bottom">
      <Link to="/$org/billing" params={{ org }} className="balance-chip quota-chip">
        {u.quotas.map((q) => (
          <span key={q} className="quota-chip-row" data-full={full(q, u) || undefined}>
            <span className="muted">{q === 'plan' ? (poolOnly(u) ? `${u.plan.name} plan` : `Private · ${u.plan.name}`) : 'Open source'}</span>
            <span className="mono balance-chip-num">
              {q === 'plan' && u.unlimited ? n(used(q, u)) : `${n(used(q, u))} / ${n(total(q, u))}`}
            </span>
          </span>
        ))}
        <span className="muted">credits this month</span>
      </Link>
    </Tooltip>
  )
}

/** The billing page's cards: one per quota, side by side, each with the projects it pays for, this month's credits and
 * a meter. `children` goes in the plan's card (pack credits, running out). */
export function QuotaCards({ u, renews, children }: { u: Usage; renews: string; children?: ReactNode }) {
  return (
    <div className="quota-grid" data-count={u.quotas.length}>
      {u.quotas.map((q) => (
        <section key={q} className="panel usage-panel quota-card" aria-label={quotaTitle(q, u)}>
          <h2 className="quota-title">{quotaTitle(q, u)}</h2>
          <div className="muted">{q === 'plan' ? planLine(u) : poolLine(u)}</div>
          <div className="balance-big mono">{n(used(q, u))}</div>
          <div className="muted">
            {q === 'plan' && u.unlimited
              ? `credits used this month, with no limit`
              : `of ${n(total(q, u))} credits this month${q === 'open_source' ? ', used first' : ''}`}
          </div>
          {q === 'plan' && u.credit_override && <div className="muted">{overrideLine(u.credit_override, u.plan.included_credits)}</div>}
          {!(q === 'plan' && u.unlimited) && (
            <div
              className="meter"
              role="meter"
              aria-label={`${quotaTitle(q, u)}: credits used this month`}
              aria-valuemin={0}
              aria-valuemax={total(q, u)}
              aria-valuenow={used(q, u)}
              data-full={full(q, u) || undefined}
            >
              <span style={{ width: `${Math.min(1, used(q, u) / Math.max(1, total(q, u))) * 100}%` }} />
            </div>
          )}
          {q === 'open_source' && full(q, u) && (
            <p className="notice" data-tone="changed">
              The pool is used up until {renews}, so open source builds use the plan’s credits.
            </p>
          )}
          {q === 'plan' && children}
        </section>
      ))}
    </div>
  )
}

function planLine(u: Usage) {
  if (poolOnly(u)) return 'Open source projects use these once the pool is used up.'
  return u.plan_projects > 0 ? `${u.plan.name} plan · ${projectCount(u.plan_projects)}` : `${u.plan.name} plan`
}

function poolLine(u: Usage) {
  const who = 'Free on any plan, for projects with a public repository under an OSI-approved licence'
  return u.open_source.projects > 0 ? `${projectCount(u.open_source.projects)} · ${who}.` : `${who}.`
}
