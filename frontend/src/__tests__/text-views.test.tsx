import { describe, expect, it } from 'vitest'
import { fireEvent, render } from '@testing-library/react'
import { TextSnapshot } from '../components/TextSnapshot'
import type { SnapshotData } from '../api/types'

const data = (state: string, text_diff: unknown[], base: string | null, head: string | null) =>
  ({
    snapshot: { state },
    pages: [{ text_diff }],
    text: { format: 'json', base_lines: 3, head_lines: 3, json_changes: [], json_changes_truncated: false, note: null, base, head },
  }) as unknown as SnapshotData

const view = (d: SnapshotData) =>
  render(<TextSnapshot data={d} hunks={[]} trailing={0} full={false} loadingFull={false} onToggleFull={() => {}} active={0} hunkRef={() => {}} />)

describe('text snapshot views', () => {
  it('shows an unchanged snapshot as it is, with no diff chrome', () => {
    const json = '{\n  "total": 65\n}'
    const { container, queryByText, queryByRole } = view(data('unchanged', [], json, json))
    // The snapshot's pill above says it's unchanged; there's one version, so no views to pick
    expect(queryByText('No changes')).toBeNull()
    expect(queryByRole('radiogroup')).toBeNull()
    expect(container.querySelector('.tdiff-banner')).toBeNull()
    expect(container.textContent).toContain('"total": 65')
    expect(container.textContent).not.toContain('No differences')
  })

  it('offers each version of a changed snapshot', () => {
    const lines = [{ tag: '-', text: '"total": 65', base_line: 2, head_line: null }, { tag: '+', text: '"total": 71', base_line: null, head_line: 2 }]
    const { container, getByRole } = view(data('changed', lines, '{\n  "total": 65\n}', '{\n  "total": 71\n}'))
    fireEvent.click(getByRole('radio', { name: 'Baseline' }))
    expect(container.textContent).toContain('Baseline at that time')
    expect(container.textContent).toContain('"total": 65')
    fireEvent.click(getByRole('radio', { name: 'This build' }))
    expect(container.textContent).toContain('"total": 71')
  })
})
