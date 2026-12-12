/** Two offset pages: base and head. */
export function Mark({ size = 20 }: { size?: number }) {
  return (
    <svg className="mark" width={size} height={size} viewBox="0 0 20 20" aria-hidden>
      <rect x="2.5" y="1.5" width="10" height="13" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <rect x="7.5" y="5.5" width="10" height="13" rx="1.5" className="mark-head" strokeWidth="1.6" />
    </svg>
  )
}

export function LogoInner() {
  return (
    <>
      <Mark />
      <span>VisualCI</span>
    </>
  )
}

/** The site's logo: an ordinary link home, for the prerendered landing page and the docs, which have no router. The
 * app's is AppLogo (AppLogo.tsx), apart so the site's pages don't load the router (sc-12734). */
export function Logo() {
  return (
    <a href="/" className="logo" aria-label="VisualCI home">
      <LogoInner />
    </a>
  )
}
