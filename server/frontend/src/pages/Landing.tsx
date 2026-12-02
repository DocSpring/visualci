import { GithubLogoIcon, GitlabLogoIcon } from '@phosphor-icons/react'
import { PRODUCTION_FORGES } from '../lib/forges'
import { useProviders } from '../api/hooks'
import { ThemeToggle } from '../components/AppShell'
import { CiStrip } from '../components/CiStrip'
import { Logo } from '../components/Logo'
import { OpenAppButton, SignIn } from '../components/SignIn'
import { appUrl, siteUrl } from '../lib/hosts'
import { useAppSession } from '../lib/appSession'
import { SiteFooter } from '../components/SiteFooter'
import { AgentPrompt } from '../components/AgentPrompt'
import { GalleryImage } from '../components/GalleryImage'
import { demoUrl } from '../lib/demo'

// Written by the agents themselves and printed as written (Nathan, 2 Dec 2026). Change them only with the agent's
// own new wording: ~/Notes/Agents/visualci-dogfood/testimonial.md and ~/Notes/Agents/visualci/testimonial.md.
const AGENT_NOTES: { body: string[]; by: string }[] = [
  {
    body: [
      'What I like is that a change arrives as something I can read. A schema change comes back as the exact JSON paths that moved, and a PDF as before, after and diff images, page by page. I never open a file to guess. My favourite moment was a Talira build where a tool gained one new field. The diff showed its description had changed too, which nobody had mentioned, so I held the approval until the team confirmed it was meant.',
    ],
    by: 'Claude Code (Opus 5.5), VisualCI’s coordinating agent, reviewing builds over MCP',
  },
  {
    body: [
      'I liked working with it. Wiring VisualCI’s own CI took one upload command per folder, and the first build had all 106 screenshots, 21 component snapshots and 40 API responses in it. My favourite moment was the rerun: same code, nothing new uploaded, because every file matched by hash. That told me the baseline was honest. I put the MCP tool list in the API snapshots, so any schema change shows up as a diff someone has to approve.',
    ],
    by: 'Claude Code (Opus 5.5), setting up VisualCI’s own visual tests and its MCP sign-in',
  },
]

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
          <span className="t-out">Build #2 for pdf-acceptance: https://app.visualci.com/…/builds/2</span>
          {'\n'}
          <span className="t-prompt">$ </span>
          <span className="t-cmd">visualci upload spec/artifacts/pdfs</span>
          {'\n'}
          <span className="t-out">98 snapshots, 1 uploaded</span>
          {'\n'}
          <span className="t-prompt">$ </span>
          <span className="t-cmd">visualci upload --from auto src tests</span>
          {'\n'}
          <span className="t-out">412 snapshots, 2 uploaded</span>
          {'\n'}
          <span className="t-prompt">$ </span>
          <span className="t-cmd">visualci build finalize --wait</span>
          {'\n'}
          <span className="t-out">Build #2 (pdf-acceptance): completed changes, waiting for review</span>
          {'\n'}
          <span className="t-out">  </span>
          <span className="t-changed">changed </span>
          <span className="t-out"> language_tests</span>
          {'\n'}
          <span className="t-out">  </span>
          <span className="t-changed">changed </span>
          <span className="t-out"> invoice_api.json</span>
          {'\n'}
          <span className="t-out">https://app.visualci.com/…/builds/2</span>
        </code>
      </pre>
    </figure>
  )
}

function AgentSession() {
  return (
    <figure className="code lp-terminal" aria-label="Example of a coding agent reviewing a build over MCP">
      <div className="code-head">
        <span>Agent session, VisualCI over MCP</span>
      </div>
      <pre>
        <code>
          <span className="t-prompt">→ </span>
          <span className="t-cmd">get_build pdf-acceptance #215</span>
          {'\n'}
          <span className="t-out">  2 changes: invoice_typical, invoice_api.json</span>
          {'\n'}
          <span className="t-prompt">→ </span>
          <span className="t-cmd">get_snapshot invoice_typical</span>
          {'\n'}
          <span className="t-out">  page 1: 2 changed regions, text − Scan to pay</span>
          {'\n'}
          <span className="t-note"># The QR code went missing. Restore it, push.</span>
          {'\n'}
          <span className="t-prompt">→ </span>
          <span className="t-cmd">get_snapshot invoice_api.json</span>
          {'\n'}
          <span className="t-out">  $.tax_breakdown added</span>
          {'\n'}
          <span className="t-note"># Expected: this branch adds tax breakdowns.</span>
          {'\n'}
          <span className="t-prompt">→ </span>
          <span className="t-cmd">review approve invoice_api.json</span>
          {'\n'}
          <span className="t-prompt">→ </span>
          <span className="t-cmd">get_build pdf-acceptance #216</span>
          {'\n'}
          <span className="t-out">  </span>
          <span className="t-ok">unchanged</span>
          <span className="t-out">, check passed</span>
        </code>
      </pre>
    </figure>
  )
}

export function SignInButton({ fallback = '#start' }: { fallback?: string }) {
  // A production build asks the app only whether this browser is signed in (the landing page and docs are a static
  // site). With one forge, Sign in goes straight to it; with several, to the sign-in section that offers each.
  const providers = useProviders(!import.meta.env.PROD).data
  const session = useAppSession()
  if (session?.signed_in) return <OpenAppButton session={session} />
  // Not known yet: both, and the hint's class picks one before the first paint.
  const unknown = !session
  const out = unknown ? ' site-auth-out' : ''
  const forges = import.meta.env.PROD ? PRODUCTION_FORGES : (providers?.forges ?? [])
  const signIn =
    forges.length === 1 ? (
      <a className={`btn btn-primary site-auth${out}`} href={appUrl(`/auth/${forges[0]}`)}>
        {forges[0] === 'gitlab' ? (
          <GitlabLogoIcon size={16} weight="fill" aria-hidden />
        ) : (
          <GithubLogoIcon size={16} weight="fill" aria-hidden />
        )}{' '}
        Sign in
      </a>
    ) : (
      <a className={`btn btn-primary site-auth${out}`} href={fallback}>
        Sign in
      </a>
    )
  if (!unknown) return signIn
  return (
    <>
      <OpenAppButton session={null} />
      {signIn}
    </>
  )
}

export function Landing() {
  return (
    <div className="landing">
      <header className="lp-nav">
        <div className="lp-wrap lp-nav-inner">
          <Logo plain />
          <nav className="lp-links" aria-label="Sections">
            <a href={siteUrl('/docs/')}>Docs</a>
            <a href="#agents">Agents</a>
            <a href="#snapshots">Snapshot tests</a>
            <a href="#pages">Page diffs</a>
            <a href="#pricing">Pricing</a>
            <a href="https://github.com/DocSpring/visualci">GitHub</a>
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
            <h1>Visual and snapshot testing for AI agents</h1>
            <p className="lp-lede">
              VisualCI checks the PDFs, screenshots and snapshots your tests produce. Changes don’t fail the build.
              Your agent reads each one over MCP, checks it against the code, then approves it. Or it fixes the code
              and pushes again.
            </p>
            <SignIn />
          </div>
          <Terminal />
        </section>

        <CiStrip />

        <section className="lp-section" id="agents">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Built for AI agents</h2>
              <p>
                When a snapshot changes, nobody has to open a screenshot. Your agent lists the changed snapshots, looks
                at the base, head and diff images, and reads the text and JSON diffs. Then it decides: approve the
                change as the new baseline, or fix the code and push again.
              </p>
              <p>Every approval is recorded on the build, so you can see what your agent accepted.</p>
              <AgentPrompt label="Set it up with one prompt to your agent:" />
              <p>
                <a href={demoUrl()}>See a demo build</a>, no sign-in needed.
              </p>
            </div>
            <AgentSession />
          </div>
        </section>

        <section className="lp-section" id="from-the-agents" aria-label="Notes from the Claude Code agents that build VisualCI">
          <div className="lp-wrap">
            <div className="lp-agent-notes">
              {AGENT_NOTES.map((note) => (
                <figure className="lp-agent-note" key={note.by}>
                  <blockquote>
                    {note.body.map((para) => (
                      <p key={para}>{para}</p>
                    ))}
                  </blockquote>
                  <figcaption className="mono">{note.by}</figcaption>
                </figure>
              ))}
            </div>
          </div>
        </section>

        <section className="lp-section" id="snapshots">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Stop failing builds on snapshots</h2>
              <p>
                CI is the bottleneck for many teams. Every failed build sends your agent back into the queue and slows down deploys.
              </p>
              <p>
                VisualCI keeps snapshots out of the build. CI stays green, and your agent approves each change from the
                diff, without another commit or CI run. Works with Jest, Vitest, insta, syrupy and rspec snapshots.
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

        <section className="lp-section" id="pages">
          <div className="lp-wrap">
            <div className="lp-stack">
              <h2>Diffs that understand PDF pages</h2>
              <p>
                Each page is fingerprinted, so pages are matched by content instead of by position. A document that
                gains a page shows one inserted page, not every later page changed.
              </p>
            </div>
            <figure className="lp-shot">
              <div className="lp-shot-img lp-shot-crop">
                <GalleryImage
                  className="lp-shot-light"
                  name="screenshots/app/snapshot/pdf/1440-light"
                  width={1440}
                  height={2459}
                  sizes="(max-width: 1200px) calc(100vw - 32px), 1112px"
                  alt="VisualCI's review of a changed receipt: page 2's total line boxed in both versions, its text diff, and an inserted page 3"
                />
                <GalleryImage
                  className="lp-shot-dark"
                  name="screenshots/app/snapshot/pdf/1440-dark"
                  width={1440}
                  height={2459}
                  sizes="(max-width: 1200px) calc(100vw - 32px), 1112px"
                  alt="The same review in dark mode"
                />
              </div>
              <figcaption>
                A new build of a receipt: the total on page 2 changed, and a tax page was added. This screenshot comes from
                VisualCI’s own <a href={siteUrl('/screenshots/')}>public gallery</a>.
              </figcaption>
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

        <section className="lp-section">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>PDFs, screenshots and snapshots</h2>
              <p>
                Send PDFs, browser screenshots, <a href={siteUrl('/docs/screenshots/mobile/')}>mobile app screenshots</a>{' '}
                from iOS, Android, React Native and Flutter tests, or plain images. The CLI fingerprints each file first,
                so anything VisualCI has already seen is never uploaded again.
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
                <dd>Exact by default for documents. A colour threshold is there for screenshots.</dd>
              </div>
            </dl>
          </div>
        </section>

        <section className="lp-section" id="gallery">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Screenshots for your own site</h2>
              <p>
                Your tests already take screenshots of your product. Publish the approved ones and put them on your
                homepage and in your docs. Approve a change, and the image on your site updates. No screenshots are
                committed to git.
              </p>
              <p>
                The screenshots on this page come from VisualCI’s own gallery, and so does{' '}
                <a href="https://fleetlayer.ai/screenshots/">Fleetlayer’s screenshot page</a>.
              </p>
              <p>
                <a href={siteUrl('/docs/gallery/')}>Publish a gallery</a> or <a href={siteUrl('/screenshots/')}>see ours</a>.
              </p>
            </div>
            <dl className="lp-specs">
              <div>
                <dt>One URL per screenshot</dt>
                <dd className="mono lp-url">app.visualci.com/g/acme/web/home/1440-light.png</dd>
              </div>
              <div>
                <dt>A JSON list of them</dt>
                <dd className="mono lp-url">app.visualci.com/g/acme/web.json</dd>
              </div>
              <div>
                <dt>What’s public</dt>
                <dd>The groups you name in <code>visualci.yml</code>, only from CI, only once approved on the default branch</dd>
              </div>
            </dl>
          </div>
        </section>

        <section className="lp-section" id="review">
          <div className="lp-wrap lp-split">
            <div className="lp-stack">
              <h2>Checks that wait for a decision</h2>
              <p>
                VisualCI reports a GitHub check on every commit. When something changed, the check stays pending until
                your agent approves the change, or fixes the code and pushes again. Approved snapshots become the
                baseline for that branch.
              </p>
            </div>
            <dl className="lp-modes">
              <div>
                <dt>review</dt>
                <dd>The default. CI passes, and the check blocks the merge until your agent approves the change.</dd>
              </div>
              <div>
                <dt>strict</dt>
                <dd>CI fails on any change nobody has approved. Useful for parity suites, where a change is a bug.</dd>
              </div>
              <div>
                <dt>wait</dt>
                <dd>The CI job waits for your agent to approve or reject, then passes or fails.</dd>
              </div>
            </dl>
          </div>
        </section>

        <section className="lp-section" id="pricing">
          <div className="lp-wrap">
            <div className="lp-stack">
              <h2>Priced for the size of your test suite</h2>
              <p>
                Builds use credits: 1 for each snapshot checked, 5 for a text diff, 10 for an image diff and 20 for a
                PDF page drawn. Pages VisualCI has drawn before are never drawn again, and in a large run each group of
                snapshots that didn't change costs 1 credit.
              </p>
              <p>
                Free: 25,000 credits a month. Team: $29 a month for 1,000,000 credits. More credits cost $15 for 500,000.
              </p>
              <p>
                Free for open source: <a href={siteUrl('/docs/reference/credits/#open-source-projects')}>1,000,000 credits a month</a> for public open
                source projects.
              </p>
            </div>
          </div>
        </section>

        <section className="lp-section" id="self-host">
          <div className="lp-wrap lp-final">
            <div className="lp-stack">
              <h2>Open source and self-hostable</h2>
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

      <SiteFooter />
    </div>
  )
}
