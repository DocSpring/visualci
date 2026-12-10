import { Button, Help } from './ui'
import { LOCAL } from '../lib/local'

export type PageAction = 'variant' | 'ignore'

/**
 * A changed page's two actions for flaky cases, named for what they do, with one (?) beside them that a tap opens on a
 * phone (sc-11296). Approve and reject stay the main decision; these are for a page that renders two right ways or a
 * harmless difference nobody needs to see again.
 */
export function PageActions({ busy, onAction }: { busy: (a: PageAction) => boolean; onAction: (a: PageAction) => void }) {
  return (
    <span className="page-actions">
      <Button size="sm" loading={busy('variant')} onClick={() => onAction('variant')}>
        Also accept this version
      </Button>
      {!LOCAL && (
        <Button size="sm" loading={busy('ignore')} onClick={() => onAction('ignore')}>
          Always ignore changes in these areas
        </Button>
      )}
      {LOCAL ? (
        <Help label="What does this do?" side="bottom">
          Saves this page as a variant beside its reference (<code>name.v2.png</code>) and stages it in git. Runs that
          render the page exactly like this then pass too. The reference stays.
        </Help>
      ) : (
      <Help label="What do these do?" side="bottom">
        <strong>Also accept this version:</strong> Builds that render this page exactly like this also pass. The
        approved baseline stays.
        <br />
        <strong>Always ignore changes in these areas:</strong> Later changes in exactly these areas pass without review,
        even real bugs. Use only for content that changes every run, like a timestamp.
      </Help>
      )}
    </span>
  )
}
