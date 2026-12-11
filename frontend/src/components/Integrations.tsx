import { siteUrl } from '../lib/hosts'
import { integrationRows } from '../lib/integrations'
import './integrations.css'

// The landing page's integrations: three rows in the CI strip's shape, each logo a link to its setup guide. The list
// is lib/integrations.ts; the logos are symbols in public/integrations.svg, which keeps their paths out of the script.
export function Integrations() {
  return (
    <section className="lp-ci lp-integrations" aria-label="Works with">
      {integrationRows.map((row) => (
        <div key={row.id} className="lp-wrap lp-ci-inner">
          <p className="lp-ci-title" id={`lp-int-${row.id}`}>
            {row.title}
          </p>
          <ul
            className={row.columns ? 'lp-ci-logos lp-ci-columns' : 'lp-ci-logos'}
            style={row.columns ? ({ '--columns': row.columns } as React.CSSProperties) : undefined}
            aria-labelledby={`lp-int-${row.id}`}
          >
            {row.logos.map((logo) => (
              <li key={logo.name}>
                <a href={siteUrl(logo.guide)} aria-label={`${logo.name} setup guide`}>
                  <svg viewBox={logo.viewBox} aria-hidden="true" focusable="false">
                    <use href={`/integrations.svg#${logo.icon}`} />
                  </svg>
                  <span>{logo.name}</span>
                </a>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </section>
  )
}
