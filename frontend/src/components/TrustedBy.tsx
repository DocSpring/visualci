import { useMemo, useSyncExternalStore } from 'react'
import { formatStars, type TrustedProject } from '../lib/trustedBy'

/** sessionStorage key for the screenshots' test list (scripts/screenshots/pages.mjs): read only in the browser, so
 * the prerendered page is always the build's own. */
const PREVIEW_KEY = 'vci-trusted-by-preview'
const unchanging = () => () => {}
const storedPreview = () => sessionStorage.getItem(PREVIEW_KEY)
const noPreview = () => null

/** The build's list; none where nothing set it (component tests). */
const BUILT: TrustedProject[] = typeof __VISUALCI_TRUSTED_BY__ === 'undefined' ? [] : __VISUALCI_TRUSTED_BY__

/** "Used in CI by": the projects that send VisualCI builds, one quiet row. Nothing while the list holds only our own. */
export function TrustedBy() {
  const preview = useSyncExternalStore(unchanging, storedPreview, noPreview)
  const projects = useMemo(() => (preview ? (JSON.parse(preview) as TrustedProject[]) : BUILT), [preview])
  if (projects.length === 0) return null
  return (
    <section className="lp-used" aria-labelledby="lp-used-title">
      <div className="lp-wrap lp-used-inner">
        <p className="lp-ci-title" id="lp-used-title">
          Used in CI by:
        </p>
        <ul className="lp-used-list">
          {projects.map((p) => {
            const stars = formatStars(p.stars)
            return (
              <li key={p.name}>
                <a href={p.url}>
                  {p.logo && <img src={`/trusted-by/${p.logo}`} alt="" width={20} height={20} />}
                  {p.name}
                </a>
                {stars && <span className="lp-used-stars">{stars} stars</span>}
              </li>
            )
          })}
        </ul>
      </div>
    </section>
  )
}
