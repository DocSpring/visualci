import { FileTextIcon } from '@phosphor-icons/react'
import type { ReactNode } from 'react'
import type { Region } from '../api/types'
import { Link } from '@tanstack/react-router'
import { usePageExceptions, type PageExceptionKind } from '../api/pageExceptions'
import { Ago, Button, Help } from './ui'
import { useRemoveWithUndo } from './removeWithUndo'
import { PagePreview } from './PagePreview'
import './page-exceptions.css'

type Row = {
  id: number
  name: string
  platform: string
  /** The page to name: a PDF's page (page 1 too, so one page of a longer PDF doesn't read as the whole file), or a
   * page past the first when the snapshot it was made on is gone. Null for an image. */
  page: number | null
  image: string | null
  /** An ignored change's areas on its image, boxed in the thumbnail. */
  areas?: { size: [number, number]; regions: Region[] }
  /** The page it was made on, linked from its name (sc-11457). */
  madeOn: { build: number; snapshot: string } | null
  by: string | null
  at: string
}

/**
 * The project's settings: the versions also accepted and the changes always ignored from the snapshot page's two
 * buttons, each list with Remove, the undo (sc-11441). A list shows only when it has something to undo.
 */
export function PageExceptions({ org, project, canRemove }: { org: string; project: string; canRemove: boolean }) {
  const q = usePageExceptions(org, project)
  if (!q.data) return null
  const variants: Row[] = q.data.variants.map((v) => ({ id: v.id, name: v.name, platform: v.platform, page: shownPage(v),
    image: v.image_url, madeOn: v.made_on, by: v.added_by, at: v.added_at }))
  const ignored: Row[] = q.data.ignored.map((i) => ({ id: i.id, name: i.name, platform: i.platform, page: shownPage(i),
    image: i.image_url, madeOn: i.made_on, by: i.added_by, at: i.added_at,
    areas: i.image_size && i.regions?.length ? { size: i.image_size, regions: i.regions } : undefined }))
  const props = { org, project, canRemove }
  return (
    <>
      <ExceptionList
        {...props}
        kind="variant"
        title="Also accepted versions"
        help="Builds that render these pages exactly like this also pass. The approved baseline stays. Remove one to review changes to that page again."
        rows={variants}
      />
      <ExceptionList
        {...props}
        kind="ignore"
        title="Ignored changes"
        help="Later builds that change exactly these areas of these snapshots, and nothing else, pass without review. Remove one to review changes there again."
        rows={ignored}
      />
    </>
  )
}

const shownPage = (r: { page: number; document: boolean | null }) =>
  r.document || (r.document === null && r.page > 1) ? r.page : null

/** "receipt.pdf, page 2": the row's snapshot, for its preview. */
const label = (r: Row) => (r.page !== null ? `${r.name}, page ${r.page}` : r.name)

function ExceptionList({ org, project, canRemove, kind, title, help, rows }: {
  org: string
  project: string
  canRemove: boolean
  kind: PageExceptionKind
  title: string
  help: ReactNode
  rows: Row[]
}) {
  const { run, remove } = useRemoveWithUndo(org, project)
  if (rows.length === 0) return null
  const id = `page-exceptions-${kind}`
  const busy = (r: Row) => remove.isPending && remove.variables?.id === r.id
  // An ignored change always has a thumbnail: its page, or the file icon when the page isn't kept (#555).
  const withImages = kind === 'ignore' || rows.some((r) => r.image)
  return (
    <section className="page-exceptions" aria-labelledby={id}>
      <div className="section-head">
        <h2 id={id}>
          {title} <Help label={`About ${title.toLowerCase()}`}>{help}</Help>
        </h2>
      </div>
      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Snapshot</th>
              <th className="hide-sm">Added</th>
              {canRemove && (
                <th className="num">
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody>
            {[...rows].sort((a, b) => b.at.localeCompare(a.at)).map((r) => (
              <tr key={r.id}>
                <td>
                  <span className="page-exception-name">
                    {withImages &&
                      (r.image ? (
                        <PagePreview url={r.image} label={label(r)} areas={r.areas} />
                      ) : (
                        <span className="page-exception-thumb" aria-hidden>
                          <FileTextIcon size={20} />
                        </span>
                      ))}
                    <span className="page-exception-label">
                      {r.madeOn ? (
                        <Link
                          to="/$org/$project/builds/$number/snapshots/$id"
                          params={{ org, project, number: r.madeOn.build, id: r.madeOn.snapshot }}
                          className="mono"
                        >
                          {r.name}
                        </Link>
                      ) : (
                        <span className="mono">{r.name}</span>
                      )}
                      {r.page !== null && <span className="muted">page {r.page}</span>}
                      {r.platform && <span className="muted">{r.platform}</span>}
                    </span>
                  </span>
                </td>
                <td className="hide-sm muted">
                  {r.by ? `${r.by}, ` : ''}
                  <Ago at={r.at} />
                </td>
                {canRemove && (
                  <td className="num">
                    <Button
                      size="sm"
                      loading={busy(r)}
                      onClick={() => run(kind, r.id)}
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
