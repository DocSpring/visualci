import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render } from '@testing-library/react'
import { ProjectCiSetup } from '../components/SetupChecklist'

describe('ProjectCiSetup', () => {
  it('gives an empty project the prompt for a coding agent, and the manual way on request', () => {
    const onManual = vi.fn()
    const { getByText, getByRole } = render(<ProjectCiSetup org="acme" project="web" manual={false} onManual={onManual} />)
    expect(getByText(/Set up VisualCI for the project acme\/web/)).toBeTruthy()
    fireEvent.click(getByRole('button', { name: 'I’ll set it up myself' }))
    expect(onManual).toHaveBeenCalled()
  })
})
