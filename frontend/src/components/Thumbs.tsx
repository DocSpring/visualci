import { Link } from '@tanstack/react-router'
import { LockSimpleIcon } from '@phosphor-icons/react'
import type { SnapshotRow } from '../api/types'
import { isEncrypted } from './RenderWarning'
import { PresignedImg } from './PresignedImg'
import { Pill } from './ui'

const formatGlyph = { json: '{ }', html: '</>', text: 'Aa' } as const

/** What hid an unchanged snapshot's difference, as its tile says it. */
const hiddenLabel = { masked: 'masked', within_threshold: 'within threshold' } as const

/** Snapshots as a grid of thumbnails, each linking to its page; a hidden one says what hid it. */
export function ThumbGrid({
  list,
  org,
  project,
  number,
  onExpired,
}: {
  list: SnapshotRow[]
  org: string
  project: string
  number: number
  onExpired: () => void
}) {
  return (
    <ul className="thumb-grid">
      {list.map((s) => (
        <li key={s.id}>
          <Link
            to="/$org/$project/builds/$number/snapshots/$id"
            params={{ org, project, number, id: s.id }}
            className="thumb-tile"
          >
            {s.kind === 'text' ? (
              <TextThumb s={s} />
            ) : isEncrypted(s.warning) ? (
              <EncryptedThumb />
            ) : (
              <span className="thumb">
                {s.thumbnail_url && (
                  <PresignedImg src={s.thumbnail_url} alt="" loading="lazy" onExpired={onExpired} />
                )}
              </span>
            )}
            <span className="mono thumb-name" title={s.name}>
              {s.name}
            </span>
            {s.hidden && <Pill tone="info">{hiddenLabel[s.hidden]}</Pill>}
          </Link>
        </li>
      ))}
    </ul>
  )
}

/** Text snapshots have no image: a tile with the format in its place. */
export function TextThumb({ s, large }: { s: SnapshotRow; large?: boolean }) {
  const format = s.format ?? 'text'
  return (
    <span className={`thumb thumb-text${large ? ' thumb-lg' : ''}`} data-format={format} aria-hidden>
      <span className="mono">{formatGlyph[format]}</span>
    </span>
  )
}

/** An encrypted PDF has no pages to show: a lock in place of an empty page (sc-10424). */
export function EncryptedThumb({ large }: { large?: boolean }) {
  return (
    <span className={`thumb thumb-text${large ? ' thumb-lg' : ''}`} aria-hidden>
      <LockSimpleIcon size={large ? 22 : 18} />
    </span>
  )
}
