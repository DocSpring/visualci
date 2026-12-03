import { Link } from '@tanstack/react-router'

/** Two offset pages: base and head. */
export function Mark({ size = 20 }: { size?: number }) {
  return (
    <svg className="mark" width={size} height={size} viewBox="0 0 20 20" aria-hidden>
      <rect x="2.5" y="1.5" width="10" height="13" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <rect x="7.5" y="5.5" width="10" height="13" rx="1.5" className="mark-head" strokeWidth="1.6" />
    </svg>
  )
}

/** `plain`: an ordinary link, for the prerendered landing page, which has no router. */
export function Logo({ plain = false }: { plain?: boolean }) {
  const inner = (
    <>
      <Mark />
      <span>VisualCI</span>
    </>
  )
  if (plain) {
    return (
      <a href="/" className="logo" aria-label="VisualCI home">
        {inner}
      </a>
    )
  }
  return (
    <Link to="/" className="logo" aria-label="VisualCI home">
      {inner}
    </Link>
  )
}
