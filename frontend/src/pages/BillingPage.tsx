import { useEffect, useRef, useState } from 'react'
import { Link, useParams } from '@tanstack/react-router'
import { useOrg, usePlans } from '../api/hooks'
import {
  useAddPaymentMethod,
  useBillingEmail,
  useBillingPortal,
  useBuyPacks,
  useCheckout,
  useInvoices,
  useMakeDefaultMethod,
  usePaymentMethods,
  useRemoveMethod,
  useSetAutoReload,
} from '../api/billing-hooks'
import type { Org, Plan, PlansData } from '../api/types'
import { QueryState } from '../components/QueryState'
import { Button, ErrorBox, Help, Pill, Skeleton } from '../components/ui'
import { errorMessage } from '../api/client'
import { overrideLine } from '../lib/credits'
import { fullDate, money, n } from '../lib/format'

/** The billing tabs, each at its own address: /$org/billing, /$org/billing/usage and so on. */
export type BillingTab = 'plan' | 'usage' | 'payment-methods' | 'invoices'

const TABS: { id: BillingTab; label: string; to: string; admin?: boolean }[] = [
  { id: 'plan', label: 'Plan', to: '/$org/billing' },
  { id: 'usage', label: 'Usage', to: '/$org/billing/usage' },
  { id: 'payment-methods', label: 'Payment methods', to: '/$org/billing/payment-methods', admin: true },
  { id: 'invoices', label: 'Invoices', to: '/$org/billing/invoices', admin: true },
]

const kindLabel: Record<string, string> = {
  build: 'Build',
  render: 'Build',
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

export function BillingPage({ tab }: { tab: BillingTab }) {
  const { org } = useParams({ strict: false }) as { org: string }
  const q = useOrg(org)
  const plans = usePlans()
  const checkout = useCheckout(org)
  const portal = useBillingPortal(org)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const o = q.data
  const u = o.usage
  const canPay = o.role === 'admin'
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

      <nav className="tabs" aria-label="Billing sections">
        {TABS.filter((t) => canPay || !t.admin).map((t) => (
          <Link key={t.id} to={t.to} params={{ org }} data-active={tab === t.id || undefined}>
            {t.label}
          </Link>
        ))}
      </nav>

      {tab === 'payment-methods' && canPay && <PaymentMethods org={org} />}
      {tab === 'invoices' && canPay && <Invoices org={org} />}

      {tab === 'plan' && (
      <>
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
          {u.credit_override && <div className="muted">{overrideLine(u.credit_override, u.plan.included_credits)}</div>}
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
          {(u.open_source.projects > 0 || u.open_source.used > 0) && (
            <div className="pool">
              <div className="muted">
                Open source: <span className="mono">{n(u.open_source.used)}</span> of {n(u.open_source.pool)}{' '}
                <Help label="About open source credits">
                  Projects public here, with a public GitHub repository under an OSI-approved licence, use these free
                  credits first, on any plan.
                </Help>
              </div>
              <div
                className="meter"
                role="meter"
                aria-label="Open source credits used this month"
                aria-valuemin={0}
                aria-valuemax={u.open_source.pool}
                aria-valuenow={u.open_source.used}
                data-full={u.open_source.used >= u.open_source.pool || undefined}
              >
                <span style={{ width: `${Math.min(1, u.open_source.used / u.open_source.pool) * 100}%` }} />
              </div>
            </div>
          )}
          {(u.plan.credit_packs || u.pack_credits > 0) && (
            <div className="muted">
              <span className="mono">{n(u.pack_credits)}</span> pack credits
            </div>
          )}
          {u.out_of_credits && (
            <p className="notice" data-tone="removed">
              {u.plan.credit_packs
                ? 'Your monthly and pack credits are used up, so new builds aren’t compared. Buy a pack below, or raise the automatic reload limit.'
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
                        {!current && p.id !== 'free' && o.subscribed && (
                          <Button
                            variant="primary"
                            size="sm"
                            disabled={!canPay}
                            loading={portal.isPending}
                            onClick={() => portal.mutate()}
                          >
                            Pay the open invoice
                          </Button>
                        )}
                        {!current && p.id !== 'free' && !o.subscribed && (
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
              <SelfHostedNote payments={plans.data.stripe_enabled} />
              {plans.data.stripe_enabled && !canPay && (
                <p className="muted hint">Only admins can change the plan.</p>
              )}
              {checkout.isError && <p className="field-error">{errorMessage(checkout.error)}</p>}
              {portal.isError && <p className="field-error">{errorMessage(portal.error)}</p>}
            </>
          )}
        </section>
      </div>

      {plans.data && <CreditPacks org={o} plans={plans.data} canPay={canPay} />}
      {canPay && <BillingEmail org={o.slug} current={o.billing_email} />}
      </>
      )}

      {tab === 'usage' && (
      <>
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

      {o.usage_by_project.length > 0 && (
        <section>
          <div className="section-head">
            <h2>By project</h2>
          </div>
          <div className="table-wrap">
            <table className="tbl">
              <thead>
                <tr>
                  <th>Project</th>
                  <th className="num">Credits this month</th>
                  <th className="num hide-sm">From open source credits</th>
                </tr>
              </thead>
              <tbody>
                {o.usage_by_project.map((p, i) => (
                  <tr key={`${p.project}-${i}`}>
                    <td>
                      {p.name} {p.open_source && <Pill tone="accent">open source</Pill>} {p.deleted && <Pill>deleted</Pill>}
                    </td>
                    <td className="num mono">{n(p.credits)}</td>
                    <td className="num mono hide-sm">{n(p.open_source_credits)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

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
      </>
      )}
    </div>
  )
}

/** A server without payments (a self-hosted one) says so; hosted billing doesn't. */
export function SelfHostedNote({ payments }: { payments: boolean }) {
  if (payments) return null
  return (
    <p className="muted hint">
      Payments aren’t set up on this server. Self-hosting is free: VisualCI is open source under{' '}
      <span className="nowrap">Apache-2.0</span>.
    </p>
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
  // Buying is the page's next step only when credits are used up or nearly gone (under the reload threshold)
  const low = u.out_of_credits || Math.max(u.included_credits - u.credits_this_month, 0) + u.pack_credits < pack.reload_below
  // The out-of-credits email's "Buy a credit pack" (?buy=pack): straight on to Stripe's checkout, once, for someone
  // who can pay. Anyone else sees the page as it is.
  const started = useRef(false)
  useEffect(() => {
    const params = new URLSearchParams(window.location.search)
    if (started.current || params.get('buy') !== 'pack' || !enabled) return
    started.current = true
    params.delete('buy')
    const rest = params.toString()
    window.history.replaceState(null, '', `${window.location.pathname}${rest ? `?${rest}` : ''}`)
    buy.mutate(1)
  }, [enabled, buy])

  return (
    <section>
      <div className="section-head">
        <h2>Credit packs</h2>
      </div>
      <p className="muted">
        {n(pack.credits)} credits for {money(pack.price_cents)} that never expire.
        {!onTeam && ' Team plan only.'}
      </p>
      <div className="pack-row">
        <Button
          variant={low ? 'primary' : 'secondary'}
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
        <span className="field-label">
          <label htmlFor="auto-reload-packs">Automatic reloads</label>
          <Help label="About automatic reloads">
            When fewer than {n(pack.reload_below)} credits are left, VisualCI buys a pack with the subscription’s card, up
            to this many a month. 0 turns them off.
          </Help>
        </span>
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
            packs a month{valid && parsed > 0 ? ` (at most ${money(parsed * pack.price_cents)})` : ''}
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

function cardLabel(m: { type: string; brand: string | null; last4: string | null }) {
  const brand = m.brand ? m.brand[0].toUpperCase() + m.brand.slice(1) : m.type.replace(/_/g, ' ')
  return m.last4 ? `${brand} •••• ${m.last4}` : brand
}

/** Payment methods: the cards (and other methods) on file, the default marked, added through Stripe Checkout. */
function PaymentMethods({ org }: { org: string }) {
  const q = usePaymentMethods(org)
  const add = useAddPaymentMethod(org)
  const makeDefault = useMakeDefaultMethod(org)
  const remove = useRemoveMethod(org)
  const [confirming, setConfirming] = useState<string | null>(null)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const methods = q.data.methods
  return (
    <section>
      <div className="section-head">
        <h2>Payment methods</h2>
        <Button size="sm" variant="primary" loading={add.isPending} onClick={() => add.mutate()}>
          Add payment method
        </Button>
      </div>
      {add.isError && <p className="field-error">{errorMessage(add.error)}</p>}
      {(makeDefault.isError || remove.isError) && (
        <p className="field-error">{errorMessage(makeDefault.error ?? remove.error)}</p>
      )}
      {methods.length === 0 ? (
        <p className="muted">No payment methods.</p>
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <tbody>
              {methods.map((m) => (
                <tr key={m.id}>
                  <td>
                    {cardLabel(m)} {m.default && <Pill tone="accent">default</Pill>}
                  </td>
                  <td className="muted mono nowrap">
                    {m.exp_month && m.exp_year ? `${String(m.exp_month).padStart(2, '0')}/${String(m.exp_year).slice(-2)}` : ''}
                  </td>
                  <td className="num nowrap">
                    {!m.default && (
                      <Button size="sm" variant="ghost" loading={makeDefault.isPending && makeDefault.variables === m.id} onClick={() => makeDefault.mutate(m.id)}>
                        Make default
                      </Button>
                    )}
                    {confirming === m.id ? (
                      <>
                        <Button size="sm" variant="danger" loading={remove.isPending} onClick={() => remove.mutate(m.id, { onSettled: () => setConfirming(null) })}>
                          Remove
                        </Button>
                        <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                          Cancel
                        </Button>
                      </>
                    ) : (
                      <Button size="sm" variant="ghost" onClick={() => setConfirming(m.id)}>
                        Remove
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}

const invoiceStatus: Record<string, { label: string; tone?: 'added' | 'changed' | 'removed' }> = {
  paid: { label: 'paid', tone: 'added' },
  open: { label: 'open', tone: 'changed' },
  void: { label: 'void' },
  uncollectible: { label: 'uncollectible', tone: 'removed' },
}

/** Invoices: every Stripe invoice, newest first, with its PDF and Stripe's page (where an open one is paid). */
function Invoices({ org }: { org: string }) {
  const q = useInvoices(org)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const invoices = q.data.pages.flatMap((p) => p.invoices)
  return (
    <section>
      <div className="section-head">
        <h2>Invoices</h2>
      </div>
      {invoices.length === 0 ? (
        <p className="muted">No invoices yet.</p>
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>Date</th>
                <th className="hide-sm">Number</th>
                <th>Description</th>
                <th className="num">Amount</th>
                <th>Status</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {invoices.map((i) => {
                const st = invoiceStatus[i.status] ?? { label: i.status }
                return (
                  <tr key={i.id}>
                    <td className="nowrap">{fullDate(new Date(i.created * 1000).toISOString())}</td>
                    <td className="hide-sm mono muted">{i.number}</td>
                    <td>{i.description}</td>
                    <td className="num mono nowrap">{money(i.total, i.currency)}</td>
                    <td>
                      <Pill tone={st.tone}>{st.label}</Pill>
                    </td>
                    <td className="num nowrap">
                      {i.status === 'open' && i.url && (
                        <a className="btn btn-primary btn-sm" href={i.url}>
                          Pay
                        </a>
                      )}{' '}
                      {i.pdf && <a href={i.pdf}>PDF</a>}{' '}
                      {i.url && i.status !== 'open' && <a href={i.url}>View</a>}
                    </td>
                  </tr>
                )
              })}
            </tbody>
          </table>
        </div>
      )}
      {q.hasNextPage && (
        <Button size="sm" loading={q.isFetchingNextPage} onClick={() => q.fetchNextPage()}>
          More
        </Button>
      )}
    </section>
  )
}

/** Where billing emails go: an address of its own, or (empty) the organization's admins. */
export function BillingEmail({ org, current }: { org: string; current: string | null }) {
  const save = useBillingEmail(org)
  const [value, setValue] = useState(current ?? '')
  return (
    <section>
      <div className="section-head">
        <h2>
          Billing email{' '}
          <Help label="About the billing email">
            Low credits, packs bought, failed payments and plan changes go here instead of to every admin. Leave it empty
            to send them to the admins.
          </Help>
        </h2>
      </div>
      <form
        className="input-row"
        onSubmit={(e) => {
          e.preventDefault()
          save.mutate(value.trim())
        }}
      >
        <label htmlFor="billing-email" className="sr-only">
          Billing email
        </label>
        <input
          id="billing-email"
          className="input"
          type="email"
          placeholder="The admins"
          value={value}
          onChange={(e) => setValue(e.target.value)}
        />
        <Button type="submit" disabled={value.trim() === (current ?? '')} loading={save.isPending}>
          Save
        </Button>
      </form>
      {save.isError && <p className="field-error">{errorMessage(save.error)}</p>}
    </section>
  )
}
