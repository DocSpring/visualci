import { getRouteApi } from '@tanstack/react-router'
import { useBillingPortal, useCheckout, useOrg, usePlans } from '../api/hooks'
import type { Plan } from '../api/types'
import { QueryState } from '../components/QueryState'
import { Button, ErrorBox, Pill, Skeleton } from '../components/ui'
import { errorMessage } from '../api/client'
import { fullDate, money, n } from '../lib/format'

const route = getRouteApi('/_app/$org/billing')

const kindLabel: Record<string, string> = {
  build: 'Build',
  render: 'Build',
  summary: 'AI summary',
}

function shortDate(iso: string | null) {
  if (!iso) return ''
  return new Date(iso).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

function planLine(p: Plan) {
  const included = `${n(p.included_credits)} credits a month`
  return p.overage_cents_per_100k == null
    ? included
    : `${included}, then ${money(p.overage_cents_per_100k)} per 100,000`
}

export function BillingPage() {
  const { org } = route.useParams()
  const q = useOrg(org)
  const plans = usePlans()
  const checkout = useCheckout(org)
  const portal = useBillingPortal(org)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const o = q.data
  const u = o.usage
  const canPay = o.role === 'owner' || o.role === 'admin'
  const share = Math.min(1, u.credits_this_month / Math.max(1, u.included_credits))
  const rates: [string, number][] = [
    ['Snapshot checked (every snapshot a build sends, changed or not)', u.rates.snapshot_check],
    ['Text diff (JSON, HTML, plain text)', u.rates.text_diff],
    ['Image diff (a page or a screenshot)', u.rates.image_diff],
    ['PDF page drawn', u.rates.rendered_page],
  ]

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Billing</h1>
          <p className="muted page-intro-wide">
            Builds use credits for the work they need: a snapshot check is the cheapest, and drawing a PDF page costs the
            most.
          </p>
        </div>
      </div>

      <div className="billing-grid">
        <section className="panel usage-panel">
          <div className="muted">This month</div>
          <div className="balance-big mono">{n(u.credits_this_month)}</div>
          <div className="muted">
            of {n(u.included_credits)} credits on {u.plan.name}
          </div>
          <div
            className="meter"
            role="meter"
            aria-label="Credits used this month"
            aria-valuemin={0}
            aria-valuemax={u.included_credits}
            aria-valuenow={u.credits_this_month}
            data-full={u.over_allowance || undefined}
          >
            <span style={{ width: `${share * 100}%` }} />
          </div>
          <div className="muted hint">Renews {shortDate(u.renews_at)}</div>
          {u.over_allowance && (
            <p className="notice" data-tone="removed">
              This month’s free credits are used up, so new builds aren’t compared until it renews. Team includes
              1,000,000 a month.
            </p>
          )}
        </section>

        <section className="plans">
          <h2>Plans</h2>
          {plans.isPending && <Skeleton lines={2} height={52} />}
          {plans.isError && <ErrorBox error={plans.error} />}
          {plans.data && (
            <>
              <ul className="plan-list">
                {plans.data.plans.map((p) => {
                  const current = p.id === u.plan.id
                  return (
                    <li key={p.id} className="plan" data-current={current || undefined}>
                      <div>
                        <div className="plan-name">
                          {p.name} {current && <Pill tone="accent">current</Pill>}
                        </div>
                        <div className="muted">{planLine(p)}</div>
                      </div>
                      <div className="plan-price">
                        <strong className="mono">{p.price_cents === 0 ? '$0' : money(p.price_cents)}</strong>
                        <span className="muted">a month</span>
                      </div>
                      <div className="plan-action">
                        {current && p.id !== 'free' && o.subscribed && (
                          <Button
                            size="sm"
                            disabled={!canPay}
                            loading={portal.isPending}
                            onClick={() => portal.mutate()}
                          >
                            Manage
                          </Button>
                        )}
                        {!current && p.id !== 'free' && (
                          <Button
                            variant="primary"
                            size="sm"
                            disabled={!plans.data.stripe_enabled || !canPay}
                            loading={checkout.isPending && checkout.variables === p.id}
                            onClick={() => checkout.mutate(p.id)}
                          >
                            Upgrade
                          </Button>
                        )}
                      </div>
                    </li>
                  )
                })}
              </ul>
              {!plans.data.stripe_enabled && (
                <p className="muted hint">Payments aren’t set up on this server yet.</p>
              )}
              {plans.data.stripe_enabled && !canPay && (
                <p className="muted hint">Only owners and admins can change the plan.</p>
              )}
              <p className="muted hint">Self-hosting is free: VisualCI is open source under <span className="nowrap">Apache-2.0</span>.</p>
              {checkout.isError && <p className="field-error">{errorMessage(checkout.error)}</p>}
              {portal.isError && <p className="field-error">{errorMessage(portal.error)}</p>}
            </>
          )}
        </section>
      </div>

      <section>
        <div className="section-head">
          <h2>What things cost</h2>
        </div>
        <div className="table-wrap">
          <table className="tbl">
            <tbody>
              {rates.map(([label, credits]) => (
                <tr key={label}>
                  <td>{label}</td>
                  <td className="num mono">
                    {credits} {credits === 1 ? 'credit' : 'credits'}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section>
        <div className="section-head">
          <h2>Usage</h2>
        </div>
        {o.history.length === 0 ? (
          <p className="muted">No builds yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="tbl">
              <thead>
                <tr>
                  <th>Date</th>
                  <th>Type</th>
                  <th className="hide-sm">Reference</th>
                  <th className="num">Credits</th>
                </tr>
              </thead>
              <tbody>
                {o.history.map((t, i) => (
                  <tr key={i}>
                    <td className="nowrap">{fullDate(t.created_at)}</td>
                    <td>{kindLabel[t.kind] ?? t.kind}</td>
                    <td className="hide-sm muted">{t.reference}</td>
                    <td className="num mono">{n(t.credits)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  )
}
