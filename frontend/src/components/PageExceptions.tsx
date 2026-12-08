import { FileTextIcon } from '@phosphor-icons/react'
import { usePageExceptions, useRemovePageException, type PageExceptionKind } from '../api/pageExceptions'
import { Ago, Button, Help } from './ui'
import { toastFailed } from './Toast'
import './page-exceptions.css'

type Row = {
  kind: PageExceptionKind
  id: number
  name: string
  platform: string
  page: number | null
  image: string | null
  by: string | null
  at: string
}

const kindLabel: Record<PageExceptionKind, string> = { variant: 'Also accepted', ignore: 'Always ignored' }

/**
 * The project's settings: pages also accepted and diffs always ignored, from the snapshot page's two buttons, each with
 * Remove, the undo (sc-11441). Shown only when there's something to undo.
 */
export function PageExceptions({ org, project, canRemove }: { org: string; project: string; canRemove: boolean }) {
  const q = usePageExceptions(org, project)
  const remove = useRemovePageException(org, project)
  if (!q.data) return null
  const rows: Row[] = [
    ...q.data.variants.map((v) => ({ kind: 'variant' as const, id: v.id, name: v.name, platform: v.platform, page: v.page,
      image: v.image_url, by: v.added_by, at: v.added_at })),
    ...q.data.ignored.map((i) => ({ kind: 'ignore' as const, id: i.id, name: i.name, platform: i.platform, page: null,
      image: null, by: i.added_by, at: i.added_at })),
  ].sort((a, b) => b.at.localeCompare(a.at))
  if (rows.length === 0) return null
  const busy = (r: Row) => remove.isPending && remove.variables?.kind === r.kind && remove.variables.id === r.id

  return (
    <section className="page-exceptions" aria-labelledby="page-exceptions-title">
      <div className="section-head">
        <h2 id="page-exceptions-title">
          Also accepted and ignored{' '}
          <Help label="About also accepted and ignored">
            Pages a reviewer chose to also accept, and diffs they chose to always ignore. Remove one to review its changes
            again.
          </Help>
        </h2>
      </div>
      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Snapshot</th>
              <th className="hide-sm">Kind</th>
              <th className="hide-sm">Added</th>
              {canRemove && (
                <th className="num">
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={`${r.kind}-${r.id}`}>
                <td>
                  <span className="page-exception-name">
                    {r.image ? (
                      <img className="page-exception-thumb" src={r.image} alt="" loading="lazy" />
                    ) : (
                      <span className="page-exception-thumb" aria-hidden>
                        <FileTextIcon size={16} />
                      </span>
                    )}
                    <span className="mono">{r.name}</span>
                    {r.page !== null && r.page > 1 && <span className="muted">page {r.page}</span>}
                    {r.platform && <span className="muted">{r.platform}</span>}
                    <span className="muted page-exception-kind-sm">{kindLabel[r.kind]}</span>
                  </span>
                </td>
                <td className="hide-sm">{kindLabel[r.kind]}</td>
                <td className="hide-sm muted">
                  {r.by ? `${r.by}, ` : ''}
                  <Ago at={r.at} />
                </td>
                {canRemove && (
                  <td className="num">
                    <Button
                      size="sm"
                      loading={busy(r)}
                      onClick={() => remove.mutate({ kind: r.kind, id: r.id }, { onError: toastFailed })}
                    >
                      Remove
                    </Button>
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  )
}
