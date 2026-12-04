import { Link, useRouterState } from '@tanstack/react-router'
import { siteUrl } from '../lib/hosts'

/** Two offset pages: base and head. */
export function Mark({ size = 20 }: { size?: number }) {
  return (
    <svg className="mark" width={size} height={size} viewBox="0 0 20 20" aria-hidden>
      <rect x="2.5" y="1.5" width="10" height="13" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <rect x="7.5" y="5.5" width="10" height="13" rx="1.5" className="mark-head" strokeWidth="1.6" />
    </svg>
  )
}

function Inner() {
  return (
    <>
      <Mark />
      <span>VisualCI</span>
    </>
  )
}

/** `plain`: an ordinary link, for the prerendered landing page, which has no router. */
export function Logo({ plain = false }: { plain?: boolean }) {
  if (plain) {
    return (
      <a href="/" className="logo" aria-label="VisualCI home">
        <Inner />
      </a>
    )
  }
  return <AppLogo />
}

/** In the app: back to the app's home, and from the app's home on to the site. */
function AppLogo() {
  const home = useRouterState({ select: (s) => s.location.pathname === '/' })
  if (home) {
    return (
      <a href={siteUrl('/')} className="logo" aria-label="VisualCI site">
        <Inner />
      </a>
    )
  }
  return (
    <Link to="/" className="logo" aria-label="VisualCI home">
      <Inner />
    </Link>
  )
}
