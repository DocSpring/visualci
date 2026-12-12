import { Link, useRouterState } from '@tanstack/react-router'
import { siteUrl } from '../lib/hosts'
import { LogoInner } from './Logo'

/** In the app: back to the app's home, and from the app's home on to the site. */
export function AppLogo() {
  const home = useRouterState({ select: (s) => s.location.pathname === '/' })
  if (home) {
    return (
      <a href={siteUrl('/')} className="logo" aria-label="VisualCI site">
        <LogoInner />
      </a>
    )
  }
  return (
    <Link to="/" className="logo" aria-label="VisualCI home">
      <LogoInner />
    </Link>
  )
}
