import { GithubLogoIcon } from '@phosphor-icons/react'
import { useProviders } from '../api/hooks'
import { ThemeToggle } from '../components/AppShell'
import { Logo } from '../components/Logo'
import { SignIn } from '../components/SignIn'
import reviewLight from '../assets/review-light.png'
import reviewDark from '../assets/review-dark.png'

function Terminal() {
  return (
    <figure className="code lp-terminal" aria-label="Example CI run">
      <div className="code-head">
        <span>ci.sh</span>
      </div>
      <pre>
        <code>
          <span className="t-prompt">$ </span>
          <span className="t-cmd">export VISUALCI_BUILD_ID=$(visualci build create)</span>
          {'\n'}
          <span className="t-out">Build #2 for pdf-acceptance: https://visualci.com/…/builds/2</span>
          {'\n'}
          <span className="t-prompt">$ </span>
          <span className="t-cmd">visualci upload spec/artifacts/pdfs</span>
          {'\n'}
          <span className="t-out">98 snapshots, 1 uploaded</span>
          {'\n'}
          <span className="t-prompt">$ </span>
          <span className="t-cmd">visualci build finalize --wait</span>
          {'\n'}
          <span className="t-out">Build #2 (pdf-acceptance): completed changes, waiting for review</span>
          {'\n'}
          <span className="t-out">  </span>
          <span className="t-changed">changed </span>
          <span className="t-out"> language_tests</span>
        </code>
      </pre>
    </figure>
  )
}

function SignInButton() {
  const providers = useProviders().data
  if (providers?.github) {
    return (
      <a className="btn btn-primary" href="/auth/github">
        <GithubLogoIcon size={16} weight="fill" aria-hidden /> Sign in
      </a>
    )
  }
  return (
    <a className="btn btn-primary" href="#start">
      Sign in
    </a>
  )
}

export function Landing() {
  return (
    <div className="landing">
      <header className="lp-nav">
        <div className="lp-wrap lp-nav-inner">
          <Logo />
          <nav className="lp-links" aria-label="Sections">
            <a href="#pages">Page diffs</a>
            <a href="#review">Review</a>
            <a href="#pricing">Pricing</a>
            <a href="#self-host">Self-hosting</a>
          </nav>
          <div className="lp-nav-end">
            <ThemeToggle />
            <SignInButton />
          </div>
        </div>
      </header>

      <main>
        <section className="lp-wrap lp-hero" id="start">
          <div className="lp-hero-copy">
            <h1>Visual regression tests for PDFs</h1>
            <p className="lp-lede">
              Upload the PDFs your tests produce. VisualCI renders every page in one place and shows what changed, page
              by page.
            </p>
            <SignIn />
          </div>
          <Terminal />
        </section>

        <section className="lp-section">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Send PDFs, not screenshots</h2>
              <p>
                A Mac and a Linux CI machine rasterize the same PDF differently, so teams keep two sets of baselines
                and still get noise. VisualCI takes the PDF itself and renders it on the server with a pinned renderer
                and fonts.
              </p>
              <p>
                A run from your laptop and a run in CI get the same pixels and compare against the same baseline.
                Invoices, statements, reports, contracts and labels all work the same way.
              </p>
            </div>
            <dl className="lp-specs">
              <div>
                <dt>Input</dt>
                <dd>PDF files, PNG screenshots and plain text</dd>
              </div>
              <div>
                <dt>Renderers</dt>
                <dd>PDFBox or mutool, pinned in one Linux image with its fonts</dd>
              </div>
              <div>
                <dt>Resolution</dt>
                <dd>Set per project, from 36 to 600 dpi</dd>
              </div>
              <div>
                <dt>Screenshots</dt>
                <dd>Browser and mobile screenshots carry a platform tag, so each platform keeps its own baseline</dd>
              </div>
              <div>
                <dt>Matching</dt>
                <dd>Exact by default for documents. Perceptual thresholds are there for browsers.</dd>
              </div>
            </dl>
          </div>
        </section>

        <section className="lp-section" id="pages">
          <div className="lp-wrap">
            <div className="lp-stack">
              <h2>Diffs that understand pages</h2>
              <p>
                Each page is fingerprinted, so pages are matched by content instead of by position. A document that
                gains a page shows one inserted page, not every later page changed.
              </p>
            </div>
            <figure className="lp-shot">
              <div className="lp-shot-img">
                <img className="lp-shot-light" src={reviewLight} alt="The review screen: base and head pages side by side, with a text diff below" loading="lazy" />
                <img className="lp-shot-dark" src={reviewDark} alt="The review screen in dark mode" loading="lazy" />
              </div>
              <figcaption>Reviewing a changed document: base and head lined up page by page, with the text that changed.</figcaption>
            </figure>
            <div className="lp-features">
              <div className="lp-feature">
                <h3>Inserted and removed pages</h3>
                <p>Shown next to an empty slot on the other side, so a new page reads as new.</p>
              </div>
              <div className="lp-feature">
                <h3>A text diff for every page</h3>
                <p>The renderer extracts each page’s text. You see the lines that were added and removed, not only the pixels.</p>
              </div>
              <div className="lp-feature">
                <h3>Lines that moved to another page</h3>
                <p>The clearest sign of a page-break bug: the same line, now one page later.</p>
                <div className="moved" aria-label="Example of moved lines">
                  <ul>
                    <li>
                      <span className="moved-text">Item 45: Replacement filter cartridge</span>
                      <span className="mono moved-pages">page 2 → page 3</span>
                    </li>
                    <li>
                      <span className="moved-text">Subtotal</span>
                      <span className="mono moved-pages">page 2 → page 3</span>
                    </li>
                  </ul>
                </div>
              </div>
              <div className="lp-feature">
                <h3>Changed regions, highlighted</h3>
                <p>
                  Side by side, the diff image, or a slider between base and head. Every changed area is boxed, down to
                  a single ticked checkbox.
                </p>
              </div>
            </div>
          </div>
        </section>

        <section className="lp-section lp-band">
          <div className="lp-wrap">
            <div className="lp-stack">
              <h2>Unchanged documents cost nothing</h2>
              <p>
                The CLI fingerprints each PDF before uploading it. The fingerprint ignores creation dates, document IDs
                and producer strings, so a regenerated PDF that draws the same thing still matches. If VisualCI has
                seen it, nothing is uploaded, rendered or diffed.
              </p>
            </div>
            <div className="lp-figures">
              <div className="lp-figure">
                <b>98</b>
                <span>documents in the suite</span>
              </div>
              <div className="lp-figure">
                <b>97</b>
                <span>matched by fingerprint</span>
              </div>
              <div className="lp-figure">
                <b>1</b>
                <span>page rendered</span>
              </div>
              <div className="lp-figure">
                <b>1</b>
                <span>credit charged</span>
              </div>
            </div>
            <p className="lp-figure-note">A build of DocSpring’s PDF acceptance suite in which one document changed.</p>
          </div>
        </section>

        <section className="lp-section" id="review">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Approve changes in the pull request</h2>
              <p>
                VisualCI reports a GitHub check on each commit. When something changed, the CI job still passes and the
                check stays pending until someone opens the diff and approves it. Approved snapshots become the
                baseline for that branch.
              </p>
              <p>
                Run <span className="mono">visualci check</span> on your laptop to see what changed before you push.
                Local builds are rendered on the same servers, and can be viewed but not approved.
              </p>
            </div>
            <dl className="lp-modes">
              <div>
                <dt>review</dt>
                <dd>The default. CI passes, and the check blocks the merge until the change is approved.</dd>
              </div>
              <div>
                <dt>strict</dt>
                <dd>CI fails on any change nobody has approved. Useful for parity suites, where a change is a bug.</dd>
              </div>
              <div>
                <dt>wait</dt>
                <dd>The CI job waits for someone to approve or reject, then passes or fails.</dd>
              </div>
            </dl>
          </div>
        </section>

        <section className="lp-section" id="pricing">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Your coding agent can review it</h2>
              <p>
                VisualCI has an MCP server. A coding agent that broke a page can list the build’s changed snapshots,
                look at the base, head and diff images for each changed page, read the text diff, and fix the code,
                all from the same session. You review what it couldn’t fix.
              </p>
              <pre className="lp-quote mono">claude mcp add --transport http visualci https://visualci.com/mcp \
  --header "Authorization: Bearer $VISUALCI_TOKEN"</pre>
            </div>
            <div className="lp-stack">
              <h2>Pay when something changed</h2>
              <p>
                VisualCI uses prepaid credits. Renders and diffs use them. Fingerprint matches, unchanged
                snapshots and API calls are free, so a run where nothing changed costs nothing.
              </p>
              <p>Buy credit packs from your organization’s billing page.</p>
            </div>
          </div>
        </section>

        <section className="lp-section" id="self-host">
          <div className="lp-wrap lp-final">
            <div className="lp-stack">
              <h2>Open source, and you can run it yourself</h2>
              <p>
                The server, the CLI and the fingerprint library are open source, in one repository. Self-hosting needs
                Postgres, an S3-compatible bucket, and a machine for the renderers, which run sandboxed with no network
                access.
              </p>
            </div>
            <div className="lp-stack">
              <h3>Start with your own PDFs</h3>
              <SignIn />
            </div>
          </div>
        </section>
      </main>

      <footer className="lp-footer">
        <div className="lp-wrap lp-footer-inner">
          <Logo />
          <span>Visual regression testing for documents, browsers and apps.</span>
          <nav aria-label="Footer">
            <a href="#pages">Page diffs</a>
            <a href="#pricing">Pricing</a>
            <a href="#self-host">Self-hosting</a>
          </nav>
        </div>
      </footer>
    </div>
  )
}
