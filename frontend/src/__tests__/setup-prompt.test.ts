import { describe, expect, it } from 'vitest'
import { setupPrompt } from '../components/SetupChecklist'

describe('setupPrompt', () => {
  it('names the project, and leaves VISUALCI_API_URL out for the production API', () => {
    const p = setupPrompt('acme/web', 'https://api.visualci.com', 'https://mcp.visualci.com/mcp')
    expect(p).toContain('Set up VisualCI for the project acme/web in this repository')
    expect(p).toContain('create_project_token for acme/web')
    expect(p).toContain('claude mcp add --transport http visualci https://mcp.visualci.com/mcp')
    expect(p).not.toContain('VISUALCI_API_URL')
  })

  it('asks for VISUALCI_API_URL on another API host', () => {
    const p = setupPrompt('acme/web', 'https://api.visualci.test', 'https://mcp.visualci.test/mcp')
    expect(p).toContain('Set VISUALCI_API_URL=https://api.visualci.test in CI too.')
    expect(p).toContain('claude mcp add --transport http visualci https://mcp.visualci.test/mcp')
  })
})
