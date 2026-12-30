import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ProjectCiSetup, ProjectCiSnippet, ReviewChanges } from '../components/SetupChecklist'

const post = vi.hoisted(() => vi.fn(() => Promise.resolve({})))
vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), post }))

describe('ProjectCiSetup', () => {
  afterEach(cleanup)

  it('gives an empty project the prompt for a coding agent, and the manual way on request', () => {
    const setManual = vi.fn()
    const { getByText, getByRole } = render(<ProjectCiSetup org="acme" project="web" manual={false} setManual={setManual} />)
    expect(getByText(/Set up VisualCI for the project acme\/web/)).toBeTruthy()
    fireEvent.click(getByRole('button', { name: 'I’ll set it up myself' }))
    expect(setManual).toHaveBeenCalledWith(true)
  })

  it('tells the server when the prompt is copied, with the Copy button or by selecting it', async () => {
    const writeText = vi.fn(() => Promise.resolve())
    Object.assign(navigator, { clipboard: { writeText } })
    const { getByRole, getByText } = render(<ProjectCiSetup org="acme" project="web" manual={false} setManual={vi.fn()} />)
    fireEvent.click(getByRole('button', { name: 'Copy' }))
    await waitFor(() => expect(post).toHaveBeenCalledWith('/api/ui/me/prompt-copied'))
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining('Set up VisualCI for the project acme/web'))
    post.mockClear()
    fireEvent.copy(getByText(/Set up VisualCI for the project acme\/web/))
    expect(post).toHaveBeenCalledExactlyOnceWith('/api/ui/me/prompt-copied')
    post.mockClear()
  })

  it('leads back from the manual way to the coding agent', () => {
    const setManual = vi.fn()
    const { getByRole } = render(
      <QueryClientProvider client={new QueryClient()}>
        <ProjectCiSetup org="acme" project="web" manual setManual={setManual} />
      </QueryClientProvider>,
    )
    fireEvent.click(getByRole('radio', { name: 'CircleCI' }))
    expect(getByRole('button', { name: 'Create a token' })).toBeTruthy()
    fireEvent.click(getByRole('button', { name: 'Use a coding agent instead' }))
    expect(setManual).toHaveBeenCalledWith(false)
  })

  it('offers a project with a token a new one only for a CI without it, beside the snippet', () => {
    const { getByRole, queryByRole } = render(
      <QueryClientProvider client={new QueryClient()}>
        <ProjectCiSetup org="acme" project="web" manual setManual={vi.fn()} hasToken />
      </QueryClientProvider>,
    )
    fireEvent.click(getByRole('radio', { name: 'CircleCI' }))
    expect(queryByRole('button', { name: 'Create a token' })).toBeNull()
    expect(getByRole('button', { name: 'Create a new one' })).toBeTruthy()
  })

  it('needs no token on GitHub Actions: the workflow signs in with its ID token', () => {
    const { queryByRole, container } = render(
      <QueryClientProvider client={new QueryClient()}>
        <ProjectCiSetup org="acme" project="web" manual setManual={vi.fn()} />
      </QueryClientProvider>,
    )
    expect(queryByRole('button', { name: 'Create a token' })).toBeNull()
    expect(container.textContent).toContain('id-token: write # VisualCI checks each run with GitHub: no token needed')
    // Said once: the snippet's comment, never a note repeating it
    expect(container.textContent?.toLowerCase().split('no token needed').length).toBe(2)
    expect(container.textContent).not.toContain('secrets.VISUALCI_TOKEN')
  })

  it('starts a project’s snippet on its forge’s CI, the same snippet the docs show', () => {
    const { getByRole, unmount } = render(<ProjectCiSnippet forge="gitlab" />)
    expect(getByRole('radio', { name: 'GitLab' }).getAttribute('aria-checked')).toBe('true')
    unmount()
    const github = render(<ProjectCiSnippet forge="github" />)
    expect(github.getByRole('radio', { name: 'GitHub Actions' }).getAttribute('aria-checked')).toBe('true')
    expect(github.container.textContent).toContain('actions/checkout@v7')
    expect(github.container.textContent).toContain('# your test command')
  })

  it('links the CI guide on the site, which serves the docs, not on the app (a stranger run hit a 404 there)', () => {
    const meta = document.createElement('meta')
    meta.name = 'visualci-site-url'
    meta.content = 'https://visualci.test'
    document.head.append(meta)
    try {
      const { getByRole } = render(<ProjectCiSnippet forge="github" />)
      expect(getByRole('link', { name: 'GitHub Actions guide' }).getAttribute('href')).toBe(
        'https://visualci.test/docs/ci/github-actions/',
      )
    } finally {
      meta.remove()
    }
  })

  it('tells someone without a coding agent that the review is theirs, and an agent user what the agent does', () => {
    const { container, rerender } = render(<ReviewChanges org="acme" projects={[]} agent={false} />)
    expect(container.textContent).toContain('wait for you on its page')
    expect(container.textContent).not.toContain('get_build')
    rerender(<ReviewChanges org="acme" projects={[]} agent />)
    expect(container.textContent).toContain('Your agent reviews each build with get_build')
  })
})
