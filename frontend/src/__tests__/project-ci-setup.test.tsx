import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { githubNewSecret, ProjectCiSetup } from '../components/SetupChecklist'

describe('ProjectCiSetup', () => {
  it('gives an empty project the prompt for a coding agent, and the manual way on request', () => {
    const setManual = vi.fn()
    const { getByText, getByRole } = render(<ProjectCiSetup org="acme" project="web" manual={false} setManual={setManual} />)
    expect(getByText(/Set up VisualCI for the project acme\/web/)).toBeTruthy()
    fireEvent.click(getByRole('button', { name: 'I’ll set it up myself' }))
    expect(setManual).toHaveBeenCalledWith(true)
  })

  it('leads back from the manual way to the coding agent', () => {
    const setManual = vi.fn()
    const { getByRole } = render(
      <QueryClientProvider client={new QueryClient()}>
        <ProjectCiSetup org="acme" project="web" manual setManual={setManual} />
      </QueryClientProvider>,
    )
    expect(getByRole('button', { name: 'Create a token' })).toBeTruthy()
    fireEvent.click(getByRole('button', { name: 'Use a coding agent instead' }))
    expect(setManual).toHaveBeenCalledWith(false)
  })

  it('links a GitHub repository to its new secret page, and nothing else', () => {
    expect(githubNewSecret('github', 'https://github.com/acme/web')).toBe('https://github.com/acme/web/settings/secrets/actions/new')
    expect(githubNewSecret('github', 'https://github.com/acme/web/')).toBe('https://github.com/acme/web/settings/secrets/actions/new')
    expect(githubNewSecret('gitlab', 'https://gitlab.com/acme/web')).toBeNull()
    expect(githubNewSecret('github', null)).toBeNull()
    expect(githubNewSecret('github', 'javascript:alert(1)')).toBeNull()
  })
})
