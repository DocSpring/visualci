import { useState } from 'react'
import { getRouteApi } from '@tanstack/react-router'
import { useBillingPortal, useBuyPacks, useCheckout, useOrg, usePlans, useSetAutoReload } from '../api/hooks'
import type { Org, Plan, PlansData } from '../api/types'
import { QueryState } from '../components/QueryState'
import { Button, ErrorBox, Help, Pill, Skeleton } from '../components/ui'
import { errorMessage } from '../api/client'
import { fullDate, money, n } from '../lib/format'

const route = getRouteApi('/_app/$org/billing')

const kindLabel: Record<string, string> = {
  build: 'Build',
  render: 'Build',
  summary: 'AI summary',
  purchase: 'Credit pack',
}

function shortDate(iso: string | null) {
  if (!iso) return ''
  return new Date(iso).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

function planLine(p: Plan) {
  const included = `${n(p.included_credits)} credits a month`
  return p.credit_packs ? `${included}, then credit packs` : `${included}, then builds pause until the 1st`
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
          <h1>
            Billing <Help>Builds use credits for their work: a snapshot check costs least, a drawn PDF page most.</Help>
          </h1>
        </div>
      </div>

      <div className="billing-grid">
        <section className="panel usage-panel">
          <div className="muted">This month</div>
          <div className="balance-big mono">{n(u.credits_this_month)}</div>
          {u.unlimited ? (
            <div className="muted">credits used on the {u.plan.name} plan, which has no limit</div>
          ) : (
            <div className="muted">
              of {n(u.included_credits)} credits on {u.plan.name}
            </div>
          )}
          {!u.unlimited && (
          <div
            className="meter"
            role="meter"
            aria-label="Credits used this month"
            aria-valuemin={0}
            aria-valuemax={u.included_credits}
            aria-valuenow={u.credits_this_month}
            data-full={u.out_of_credits || undefined}
          >
            <span style={{ width: `${share * 100}%` }} />
          </div>
          )}
          <div className="muted hint">Renews {shortDate(u.renews_at)}</div>
          {(u.plan.credit_packs || u.pack_credits > 0) && (
            <div className="muted">
              <span className="mono">{n(u.pack_credits)}</span> pack credits
            </div>
          )}
          {u.out_of_credits && (
            <p className="notice" data-tone="removed">
              {u.plan.credit_packs
                ? 'This month’s credits and your pack credits are used up, so new builds aren’t compared. Buy a pack below, or raise the limit on automatic reloads.'
                : 'This month’s free credits are used up, so new builds aren’t compared until it renews. Team includes 1,000,000 a month.'}
            </p>
          )}
          {u.billing_problem && (
            <p className="notice" data-tone="removed">
              {u.billing_problem}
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

      {plans.data && <CreditPacks org={o} plans={plans.data} canPay={canPay} />}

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
                  <td className="num mono nowrap">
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

/** Credit packs: bought by hand, or reloaded automatically when credits run low, up to a monthly limit. */
function CreditPacks({ org, plans, canPay }: { org: Org; plans: PlansData; canPay: boolean }) {
  const u = org.usage
  const pack = plans.credit_pack
  const buy = useBuyPacks(org.slug)
  const save = useSetAutoReload(org.slug)
  const [limit, setLimit] = useState(String(u.auto_reload_packs))
  const parsed = Number(limit)
  const valid = Number.isInteger(parsed) && parsed >= 0 && parsed <= plans.max_auto_reload_packs
  const onTeam = u.plan.credit_packs
  const enabled = onTeam && plans.stripe_enabled && canPay

  return (
    <section>
      <div className="section-head">
        <h2>Credit packs</h2>
      </div>
      <p className="muted">
        {n(pack.credits)} credits for {money(pack.price_cents)}, used after the monthly allowance. They don’t expire.
        {!onTeam && ' Team plan only.'}
      </p>
      <div className="pack-row">
        <Button
          variant="primary"
          size="sm"
          disabled={!enabled}
          loading={buy.isPending}
          onClick={() => buy.mutate(1)}
        >
          Buy a pack for {money(pack.price_cents)}
        </Button>
      </div>
      <form
        className="pack-reload"
        onSubmit={(e) => {
          e.preventDefault()
          if (valid) save.mutate(parsed)
        }}
      >
        <label htmlFor="auto-reload-packs">
          Automatic reloads: when fewer than {n(pack.reload_below)} credits are left, buy a pack with the
          subscription’s card, up to
        </label>
        <span className="pack-reload-input">
          <input
            id="auto-reload-packs"
            className="input mono"
            type="number"
            min={0}
            max={plans.max_auto_reload_packs}
            value={limit}
            disabled={!onTeam || !canPay}
            onChange={(e) => setLimit(e.target.value)}
          />
          <span className="muted nowrap">
            packs a month{valid && parsed > 0 ? ` (at most ${money(parsed * pack.price_cents)})` : ', off'}
          </span>
          <Button
            type="submit"
            size="sm"
            disabled={!onTeam || !canPay || !valid || (parsed === u.auto_reload_packs && !u.reloads_paused)}
            loading={save.isPending}
          >
            Save
          </Button>
        </span>
      </form>
      {onTeam && u.reloads_paused && (
        <p className="muted hint">
          Automatic reloads are paused after a failed payment. Once the card is fixed, save the limit to turn them back on.
        </p>
      )}
      {onTeam && (
        <p className="muted hint">
          {u.reloads_this_month === 0
            ? 'No automatic reloads this month.'
            : `${u.reloads_this_month} automatic ${u.reloads_this_month === 1 ? 'reload' : 'reloads'} this month.`}
        </p>
      )}
      {buy.isError && <p className="field-error">{errorMessage(buy.error)}</p>}
      {save.isError && <p className="field-error">{errorMessage(save.error)}</p>}
    </section>
  )
}
