import { ListIcon } from '@phosphor-icons/react'
import './site-menu.css'
import type { MouseEvent, ReactNode } from 'react'

/** The site header's links on a phone, where the header has no room for them: a menu button that opens the same links
 * in a panel under the header. Hidden on wider screens, which show the links themselves. */
export function SiteMenu({ children }: { children: ReactNode }) {
  // A link to a section of the same page doesn't navigate, so close the menu by hand.
  const close = (event: MouseEvent<HTMLElement>) => {
    if ((event.target as HTMLElement).closest('a')) event.currentTarget.closest('details')?.removeAttribute('open')
  }
  return (
    <details className="site-menu">
      <summary className="icon-btn" aria-label="Menu" title="Menu">
        <ListIcon size={18} aria-hidden />
      </summary>
      <nav className="site-menu-panel" aria-label="Site" onClick={close}>
        {children}
      </nav>
    </details>
  )
}
