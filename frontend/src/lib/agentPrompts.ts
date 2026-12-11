// Text a coding agent reads, not a person: the setup prompt a person pastes into their agent. check_copy.py holds it to the
// 90 words a paragraph that the server's words for agents get, not the app's 25: each step is one complete instruction.

/** How Claude Code connects to VisualCI: the plugin in production, the MCP server alone on another host (a dev server). */
export function claudeConnect(url: string): string[] {
  return url === 'https://mcp.visualci.com/mcp'
    ? ['claude plugin marketplace add DocSpring/visualci', 'claude plugin install visualci@visualci']
    : [`claude mcp add --transport http visualci ${url}`]
}

/** What to paste into the coding agent connected in the step before: it sets VisualCI up in the repository over MCP. */
export function setupPrompt(project: string, api: string, mcp: string): string {
  return [
    `Set up VisualCI for the project ${project} in this repository, using VisualCI's MCP tools.`,
    `If the VisualCI MCP tools aren't available, stop and ask me to connect VisualCI first. In Claude Code: ${claudeConnect(mcp).join(', then ')}, then /mcp to sign in.`,
    '',
    '1. Read the setup guide with get_skill (name "visualci"), then the skill for this repository\'s CI provider.',
    '2. Find the screenshots, PDFs and snapshot files the tests already produce. If there are none, propose a few screenshots of the main screens and ask me before adding tests.',
    `3. On GitHub Actions, give the workflow permissions id-token: write and contents: read: VisualCI's action signs in with the run's ID token, so no secret is needed. On any other CI, create a CI token with create_project_token for ${project} and save it as the CI secret VISUALCI_TOKEN. Never commit it.`,
    `4. Add visualci.yml, and a VisualCI step in CI after the tests that produce those files.${
      api === 'https://api.visualci.com' ? '' : ` Set VISUALCI_API_URL=${api} in CI too.`
    }`,
    '5. Open a pull request. When its VisualCI build is in, review it with get_build and get_snapshot, and tell me what you found.',
  ].join('\n')
}
