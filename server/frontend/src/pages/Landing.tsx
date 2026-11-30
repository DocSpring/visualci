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
          <Logo plain />
          <nav className="lp-links" aria-label="Sections">
            <a href="#pages">Page diffs</a>
            <a href="#snapshots">Snapshot tests</a>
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
            <h1>Review every change your tests produce</h1>
            <p className="lp-lede">
              Most visual testing tools stop at the browser. VisualCI also checks the PDFs your app generates and the
              JSON, HTML and text snapshots your tests write. Every change lands in one review, page by page and line by
              line, and the pull request waits until someone approves it.
            </p>
            <SignIn />
          </div>
          <Terminal />
        </section>

        <section className="lp-section">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Whatever your tests produce</h2>
              <p>
                Send PDFs, browser screenshots, mobile app screenshots or plain images. The CLI fingerprints each file
                first, so anything VisualCI has already seen is never uploaded again.
              </p>
              <p>
                PDFs get one extra step. A Mac and a Linux CI machine rasterize the same PDF differently, so VisualCI
                renders PDFs itself, with one pinned renderer and its fonts. A run on your laptop and a run in CI get the
                same pixels and the same baseline.
              </p>
            </div>
            <dl className="lp-specs">
              <div>
                <dt>Input</dt>
                <dd>PDFs, PNG, JPEG and WebP screenshots and images, JSON, HTML and plain text</dd>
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
                <img className="lp-shot-light" src={reviewLight} alt="The diff of a changed invoice: the missing QR code and the resized title in red" loading="lazy" />
                <img className="lp-shot-dark" src={reviewDark} alt="The diff of a changed invoice, in dark mode" loading="lazy" />
              </div>
              <figcaption>A new build of an invoice: the payment QR code is missing and the title got bigger. Changed pixels show in red.</figcaption>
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

        <section className="lp-section" id="snapshots">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Stop failing builds on snapshot changes</h2>
              <p>
                A snapshot test fails whenever its output changes, whether the change is a bug or exactly what you
                meant. So the fix is usually reflexive: run <span className="mono">jest -u</span>, commit a few hundred
                lines of updated snapshots, and let the reviewer scroll past them. The build is green again, and nobody
                read what changed.
              </p>
              <p>
                VisualCI handles snapshot changes the way it handles screenshots. CI stays green and the pull
                request’s check waits. The reviewer sees a short list of what changed, such as{' '}
                <span className="mono">$.total 4800 → 4850</span>, approves it, and the new output becomes the
                baseline.
              </p>
              <p>
                JSON is compared with its keys sorted, and HTML with its attributes sorted and whitespace collapsed, so
                reformatting never shows up as a change. Timestamps and generated IDs are ignored per project, by JSON
                path or regular expression. The CLI reads the files Jest, Vitest, insta, syrupy and rspec-snapshot
                already write.
              </p>
              <pre className="lp-quote lp-code mono">{'visualci upload --from auto src tests'}</pre>
            </div>
            <section className="json-changes lp-json" aria-label="Example of a changed JSON snapshot">
              <h3>
                invoice_api.json <span className="muted mono">3 changes</span>
              </h3>
              <ul>
                <li data-op="changed">
                  <code className="jc-path">$.line_items[2].price</code>
                  <span className="jc-values mono">
                    <span className="td-del">1200</span>
                    <span className="muted" aria-label="changed to">
                      {' → '}
                    </span>
                    <span className="td-add">1250</span>
                  </span>
                </li>
                <li data-op="changed">
                  <code className="jc-path">$.total</code>
                  <span className="jc-values mono">
                    <span className="td-del">4800</span>
                    <span className="muted" aria-label="changed to">
                      {' → '}
                    </span>
                    <span className="td-add">4850</span>
                  </span>
                </li>
                <li data-op="added">
                  <code className="jc-path">$.tax_breakdown</code>
                  <span className="jc-values mono">
                    <span className="muted">added </span>
                    <span className="td-add">{'{…}'}</span>
                  </span>
                </li>
              </ul>
              <p className="muted lp-json-note">
                <span className="mono">$.generated_at</span> changed too, and is ignored by the project’s rules.
              </p>
            </section>
          </div>
        </section>

        <section className="lp-section lp-band">
          <div className="lp-wrap">
            <div className="lp-stack">
              <h2>Unchanged files cost nothing</h2>
              <p>
                The CLI fingerprints every file before uploading it: images by their pixels, PDFs by what they draw. A
                PDF's fingerprint ignores creation dates, document IDs and producer strings, so a regenerated PDF that
                draws the same thing still matches. If VisualCI has seen it, nothing is uploaded, rendered or diffed.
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
            </div>
            <div className="lp-stack">
              <h2>Priced for the size of your suite</h2>
              <p>
                Builds use credits: 1 for each snapshot checked, 5 for a text diff, 10 for an image diff and 20 for a
                PDF page drawn. Pages VisualCI has drawn before are never drawn again.
              </p>
              <p>
                Free: 25,000 credits a month, plenty for a small project. Team: $29 a month for 1,000,000, then $15 packs of
                500,000, paid up front. Other tools bill
                every screenshot in every build at a fraction of a cent to several cents each.
              </p>
            </div>
            <pre className="lp-quote lp-code lp-split-row mono">
              {'claude mcp add --transport http visualci https://visualci.com/mcp --header "Authorization: Bearer $VISUALCI_TOKEN"'}
            </pre>
          </div>
        </section>

        <section className="lp-section" id="self-host">
          <div className="lp-wrap lp-final">
            <div className="lp-stack">
              <h2>Open source, and you can run it yourself</h2>
              <p>
                The server, the CLI and the fingerprint library are open source under Apache-2.0, in one repository. Self-hosting needs
                Postgres, an S3-compatible bucket, and a machine for the renderers, which run sandboxed with no network
                access.
              </p>
            </div>
            <div className="lp-stack">
              <h3>Start with your own tests</h3>
              <SignIn />
            </div>
          </div>
        </section>
      </main>

      <footer className="lp-footer">
        <div className="lp-wrap lp-footer-inner">
          <Logo plain />
          <span>Visual regression and snapshot testing for documents, browsers, apps and data.</span>
          <nav aria-label="Footer">
            <a href="#pages">Page diffs</a>
            <a href="#snapshots">Snapshot tests</a>
            <a href="#pricing">Pricing</a>
            <a href="#self-host">Self-hosting</a>
          </nav>
        </div>
      </footer>
    </div>
  )
}
