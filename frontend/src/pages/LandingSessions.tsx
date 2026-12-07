/** The homepage's two example sessions: a CI run that uploads to VisualCI, and a coding agent reviewing the build
 * over MCP. */

export function Terminal() {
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

export function AgentSession() {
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
