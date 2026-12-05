import { CopyButton } from './ui'
/** The one-line setup for coding agents, to copy: the agent fetches install.md and follows it. Always visualci.com's,
 * the only one worth giving an agent (a dev server or CI capture would otherwise show its own address). */
export const AGENT_PROMPT = 'Fetch https://visualci.com/install.md and follow it'
// Split after the host, where a narrow screen may wrap it.
const SPLIT = AGENT_PROMPT.indexOf('install.md')
const [PROMPT_HEAD, PROMPT_TAIL] = [AGENT_PROMPT.slice(0, SPLIT), AGENT_PROMPT.slice(SPLIT)]

export function AgentPrompt({ label = 'Or ask your coding agent:' }: { label?: string }) {
  return (
    <div className="agent-prompt">
      <span className="agent-prompt-label">{label}</span>
      <div className="setup-prompt">
        <span className="mono agent-prompt-text">
          {/* A narrow screen wraps it after the host, never inside "install.md". */}
          {PROMPT_HEAD}
          <wbr />
          {PROMPT_TAIL}
        </span>
        <CopyButton text={AGENT_PROMPT} />
      </div>
    </div>
  )
}
