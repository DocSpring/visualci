import { Button, Help } from './ui'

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
      <Button size="sm" loading={busy('ignore')} onClick={() => onAction('ignore')}>
        Always ignore changes in these areas
      </Button>
      <Help label="What do these do?" side="bottom">
        <strong>Also accept this version:</strong> Builds that render this page exactly like this also pass. The
        approved baseline stays.
        <br />
        <strong>Always ignore changes in these areas:</strong> Later builds that change exactly these areas of this
        snapshot, and nothing else, pass without review, even if what changed there is a real bug. Use it only for
        content that changes on every run, such as a timestamp. Undo it in Settings → Ignored changes.
      </Help>
    </span>
  )
}
