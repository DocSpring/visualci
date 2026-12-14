import { Help } from './ui'

// The start of the warning a PDF the renderer couldn't open without its password has: it has no pages, and is compared
// by its file (sc-10424) or, since sc-10569, by its structure.
const ENCRYPTED = 'encrypted:'
const STRUCTURE = 'compared by its structure'

// The warning a PDF with no pages at all has: a result, not a failure (9 Dec 2026).
const EMPTY = 'empty:'

/** Whether a render warning says the PDF has no pages at all: shown as "No pages", compared as a PDF with none. */
export const isEmpty = (warning: string | null | undefined) => !!warning?.startsWith(EMPTY)

/** Whether a render warning says the PDF is encrypted: it has no pages, and is compared by its structure or its file. */
export const isEncrypted = (warning: string | null | undefined) => !!warning?.startsWith(ENCRYPTED)

/** Whether an encrypted PDF is compared by its structure (its page sizes and the lengths of what's encrypted) rather
 * than its bytes. */
export const byStructure = (warning: string | null | undefined) => isEncrypted(warning) && warning!.includes(STRUCTURE)

/**
 * A snapshot's render warning: one a line (a form's fallback, each blank page), or why an encrypted PDF has no pages.
 * For a changed encrypted PDF compared by its structure, `changes` lists what changed from the base, page by page, so
 * a reviewer doesn't approve or reject it blind (sc-10569).
 */
export function RenderWarning({ warning, changes }: { warning: string; changes?: string[] }) {
  const encrypted = isEncrypted(warning)
  if (isEmpty(warning)) {
    return (
      <p className="no-pages">
        No pages{' '}
        <Help label="Why no pages?">
          This PDF has none. It matches another PDF with none, and a baseline with pages shows as a change.
        </Help>
      </p>
    )
  }
  return (
    <div className="notice render-notice">
      <span className="render-warning">
        <strong>{encrypted ? 'Encrypted:' : 'Drawn with a warning:'}</strong>{' '}
        {encrypted ? warning.slice(ENCRYPTED.length).trim() : warning}
        {byStructure(warning) && (
          <>
            {' '}
            <Help label="What does it miss?">
              Its pages, their sizes and the length of everything encrypted count. An edit that keeps every encrypted
              length the same isn't seen.
            </Help>
          </>
        )}
      </span>
      {changes && changes.length > 0 && (
        <div className="structure-changes">
          <strong>What changed:</strong>
          <ul>
            {changes.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )
}

/**
 * The line over a snapshot whose pages are on one side only: a new snapshot, which has no baseline; one this build
 * didn't send, shown by its baseline; or a PDF still in both builds that went to no pages or came from none.
 */
export function OneSide({ removed, state }: { removed: boolean; state: string }) {
  return (
    <p className="one-side">
      {state === 'removed' ? (
        <>
          <strong>Removed:</strong> not in this build. The baseline is below.
        </>
      ) : state === 'added' ? (
        <>
          <strong>New:</strong> no baseline to compare with yet.
        </>
      ) : removed ? (
        <>
          <strong>This build:</strong> no pages. The baseline’s are below.
        </>
      ) : (
        <>
          <strong>Added:</strong> the baseline had no pages.
        </>
      )}
    </p>
  )
}
