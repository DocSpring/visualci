import './build-rows.css'

// Each page's loading state in its own shape (sc-11292): the same containers, classes and fixed words as the page,
// with a block where its data goes, so nothing moves when the data lands. checks/loading/* in the screenshots holds
// each one, beside the loaded page at the same width.

/** A block the size of a few characters of text, on a line of its own text's height (in a span: a flex row's item,
 * as in a header's facts, would otherwise have no line). */
function Ph({ ch, className }: { ch: number; className?: string }) {
  return (
    <span>
      <span className={`skeleton ph${className ? ` ${className}` : ''}`} style={{ width: `${ch}ch` }} aria-hidden />
    </span>
  )
}

/** A block a control's size: `width` in px (at most the row's width), `height` a small button's (28) or a button's (34). */
function Control({ width, height = 28 }: { width: number; height?: number }) {
  return <span className="skeleton ph-control" style={{ width, height }} aria-hidden />
}

// Each row's blocks, in characters: the first two columns as wide as their text usually is (a build's number and its
// branch; a project's name and its last build), so the table's columns land where the loaded table's do
const ROWS = {
  builds: [[3, 30], [3, 26], [3, 34], [3, 32], [3, 28], [3, 18]],
  projects: [[17, 12], [12, 22], [15, 16]],
}
const COUNTS = [[16, 14], [18, 12], [16, 15], [18, 13], [16, 12], [18, 14]]

/** A table of builds or projects, as ProjectPage's Builds and OrgPage's Projects draw it. */
function RowsTable({ heads, rows }: { heads: [string, string]; rows: keyof typeof ROWS }) {
  return (
    <div className="table-wrap">
      <table className="tbl build-rows">
        <thead>
          <tr>
            <th>{heads[0]}</th>
            <th>{heads[1]}</th>
            <th>Result</th>
            <th className="hide-sm">Snapshots</th>
            <th className="num">When</th>
          </tr>
        </thead>
        <tbody>
          {ROWS[rows].map(([title, sub], i) => (
            <tr key={i} className="row-clickable">
              <td className="bt-title">
                <Ph ch={title} />
              </td>
              <td className="bt-sub">
                <Ph ch={sub} />
              </td>
              <td className="bt-result">
                <Ph ch={15} className="ph-pill" />
              </td>
              <td className="hide-sm">
                <Ph ch={COUNTS[i][0]} />
              </td>
              <td className="num nowrap bt-when">
                <Ph ch={COUNTS[i][1] / 1.3} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

export function OrgSkeleton() {
  return (
    <div className="page" aria-busy="true">
      <div className="page-head">
        <div>
          <h1>
            <Ph ch={7} />
          </h1>
          <p className="muted">
            <Ph ch={20} />
          </p>
        </div>
        <span className="balance-chip">
          <span className="muted">
            <Ph ch={4} />
          </span>
          <span className="mono balance-chip-num">
            <Ph ch={16} />
          </span>
          <span className="muted">credits this month</span>
        </span>
      </div>
      <section>
        <div className="section-head">
          <h2>Projects</h2>
          {/* An admin's buttons, wide enough to wrap below the title on a phone as they do */}
          <div className="section-actions">
            <Control width={360} />
          </div>
        </div>
        <RowsTable heads={['Project', 'Last build']} rows="projects" />
      </section>
    </div>
  )
}

export function ProjectSkeleton({ tab }: { tab?: string }) {
  return (
    <div className="page" aria-busy="true">
      <div className="page-head">
        <div>
          <h1>
            <Ph ch={8} />
          </h1>
          <p className="facts">
            <Ph ch={9} />
            <Ph ch={15} />
            <Ph ch={11} />
            <Ph ch={12} />
          </p>
        </div>
      </div>
      <nav className="tabs" aria-label="Project sections">
        <a data-active={!tab || undefined}>
          Builds <Ph ch={2} className="tab-count" />
        </a>
        <a data-active={tab === 'settings' || undefined}>Settings</a>
        <a data-active={tab === 'tokens' || undefined}>
          Tokens <Ph ch={1} className="tab-count" />
        </a>
      </nav>
      {!tab ? <RowsTable heads={['Build', 'Branch']} rows="builds" /> : <div className="skeleton ph-card" aria-hidden />}
    </div>
  )
}

export function BuildSkeleton({ number }: { number?: number }) {
  return (
    <div className="page page-wide" aria-busy="true">
      <div className="page-head build-head">
        <div className="build-title">
          <h1>
            Build <span className="mono">#{number ?? <Ph ch={2} />}</span>
          </h1>
          <span className="result">
            <Ph ch={8} className="ph-pill" />
          </span>
        </div>
        {/* A build waiting for review has its buttons here: most opened from a pull request do */}
        <div className="build-actions">
          <Control width={90} height={34} />
          <Control width={100} height={34} />
          <Control width={140} height={34} />
        </div>
      </div>
      <div className="build-meta">
        {[16, 13, 8, 16, 2, 11, 11].map((ch, i) => (
          <span className="meta-item" key={i}>
            <Ph ch={ch} />
          </span>
        ))}
      </div>
      <nav className="stat-strip" aria-label="Snapshots by state">
        {[7, 5, 7, 9, 9, 5].map((ch, i) => (
          <span className="stat-cell" key={i}>
            <b className="mono">
              <Ph ch={2} />
            </b>
            <span>
              <Ph ch={ch} />
            </span>
          </span>
        ))}
      </nav>
      <section className="snap-group">
        <div className="group-head">
          <h2 className="group-title">
            <Ph ch={9} /> <Control width={126} height={28} />
          </h2>
          <Control width={300} />
        </div>
        <ul className="snap-list">
          {[22, 18, 26, 20, 16].map((ch, i) => (
            <li className="snap-item" key={i}>
              <span className="snap-link">
                <span className="thumb thumb-lg skeleton" aria-hidden />
                <span className="snap-body">
                  <span className="snap-name mono">
                    <Ph ch={ch} />
                  </span>
                  <span className="snap-sub muted">
                    <Ph ch={14} />
                  </span>
                </span>
              </span>
              <span className="snap-side">
                <Ph ch={8} className="ph-pill" />
              </span>
            </li>
          ))}
        </ul>
      </section>
    </div>
  )
}

const OWN = ['account', 'staff', 'device', 'oauth', 'github', 'auth', 'api', 'docs', 'invitations']

/** The page an address shows while it loads, for the app's frame before who's signed in is known (AppGate). */
export function skeletonFor(pathname: string) {
  const s = pathname.split('/').filter(Boolean)
  // The app's own pages (as index.html's early reads list them), and an organization's other pages
  if (!s.length || OWN.includes(s[0]) || ['repositories', 'settings', 'billing'].includes(s[1])) return null
  if (s.length === 1) return <OrgSkeleton />
  if (s.length === 2) return <ProjectSkeleton />
  if (s.length === 4 && s[2] === 'builds' && /^[1-9][0-9]*$/.test(s[3])) return <BuildSkeleton number={Number(s[3])} />
  return null
}
