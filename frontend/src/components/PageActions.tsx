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
        Also accept this
      </Button>
      <Button size="sm" loading={busy('ignore')} onClick={() => onAction('ignore')}>
        Always ignore this diff
      </Button>
      <Help label="What do these do?" side="bottom">
        <strong>Also accept this:</strong> builds that draw the page like this pass too. The baseline stays.
        <br />
        <strong>Always ignore this diff:</strong> this exact difference never needs review again.
        <br />
        Undo either in the project's settings.
      </Help>
    </span>
  )
}
