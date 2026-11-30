import { getRouteApi } from '@tanstack/react-router'
import { useCheckout, useOrg, usePacks } from '../api/hooks'
import { QueryState } from '../components/QueryState'
import { Button, ErrorBox, Skeleton } from '../components/ui'
import { errorMessage } from '../api/client'
import { fullDate, money, n } from '../lib/format'

const route = getRouteApi('/_app/$org/billing')

const kindLabel: Record<string, string> = {
  grant: 'Grant',
  purchase: 'Purchase',
  render: 'Renders',
  diff: 'Diffs',
  summary: 'AI summary',
  refund: 'Refund',
}

export function BillingPage() {
  const { org } = route.useParams()
  const q = useOrg(org)
  const packs = usePacks()
  const checkout = useCheckout(org)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const o = q.data
  const canBuy = o.role === 'owner' || o.role === 'admin'

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Billing</h1>
          <p className="muted">
            Credits pay for rendered pages and diffs. Unchanged snapshots and files VisualCI has seen before are free.
          </p>
        </div>
      </div>

      <div className="billing-grid">
        <section className="panel balance-panel">
          <div className="muted">Balance</div>
          <div className="balance-big mono">{n(o.credits_balance)}</div>
          <div className="muted">credits in {o.name}</div>
        </section>

        <section className="packs">
          <h2>Buy credits</h2>
          {packs.isPending && <Skeleton lines={3} height={52} />}
          {packs.isError && <ErrorBox error={packs.error} />}
          {packs.data && (
            <>
              {!packs.data.stripe_enabled && (
                <p className="notice" data-tone="neutral">
                  Payments aren’t set up on this server: Stripe isn’t configured.
                </p>
              )}
              <ul className="pack-list">
                {packs.data.packs.map((p) => (
                  <li key={p.id} className="pack">
                    <div>
                      <div className="pack-credits mono">{n(p.credits)}</div>
                      <div className="muted">credits</div>
                    </div>
                    <div className="pack-price">
                      <strong>{money(p.price_cents)}</strong>
                      <span className="muted mono">{money((p.price_cents / p.credits) * 1000)} per 1,000</span>
                    </div>
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={!packs.data.stripe_enabled || !canBuy}
                      loading={checkout.isPending && checkout.variables === p.id}
                      onClick={() => checkout.mutate(p.id)}
                    >
                      Buy
                    </Button>
                  </li>
                ))}
              </ul>
              {!canBuy && <p className="muted">Only owners and admins can buy credits.</p>}
              {checkout.isError && <p className="field-error">{errorMessage(checkout.error)}</p>}
            </>
          )}
        </section>
      </div>

      <section>
        <div className="section-head">
          <h2>History</h2>
        </div>
        {o.transactions.length === 0 ? (
          <p className="muted">No transactions yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="tbl">
              <thead>
                <tr>
                  <th>Date</th>
                  <th>Type</th>
                  <th className="hide-sm">Reference</th>
                  <th className="num">Amount</th>
                  <th className="num">Balance</th>
                </tr>
              </thead>
              <tbody>
                {o.transactions.map((t, i) => (
                  <tr key={i}>
                    <td className="nowrap">{fullDate(t.created_at)}</td>
                    <td>{kindLabel[t.kind] ?? t.kind}</td>
                    <td className="hide-sm muted">{t.reference}</td>
                    <td className="num mono" data-sign={t.amount >= 0 ? 'plus' : 'minus'}>
                      {t.amount > 0 ? '+' : t.amount < 0 ? '−' : ''}
                      {n(Math.abs(t.amount))}
                    </td>
                    <td className="num mono muted">{n(t.balance_after)}</td>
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
