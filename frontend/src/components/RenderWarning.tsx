// The start of the warning a PDF the renderer couldn't open without its password has: it has no pages, and is compared
// by its file (sc-10424).
const ENCRYPTED = 'encrypted:'

/** Whether a render warning says the PDF is encrypted: it has no pages, and is compared by its file. */
export const isEncrypted = (warning: string | null | undefined) => !!warning?.startsWith(ENCRYPTED)

/** A snapshot's render warning: one a line (a form's fallback, each blank page), or why an encrypted PDF has no pages. */
export function RenderWarning({ warning }: { warning: string }) {
  const encrypted = isEncrypted(warning)
  return (
    <p className="notice">
      <span className="render-warning">
        <strong>{encrypted ? 'Encrypted:' : 'Drawn with a warning:'}</strong>{' '}
        {encrypted ? warning.slice(ENCRYPTED.length).trim() : warning}
      </span>
    </p>
  )
}
