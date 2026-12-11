import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { Select, type SelectOption } from '../components/Select'
import { Tooltip } from '../components/Tooltip'

// jsdom has no ResizeObserver, pointer capture or scrollIntoView, which Radix Select uses to place the list and keep
// the highlighted option in view.
beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
  Element.prototype.hasPointerCapture ??= () => false
  Element.prototype.releasePointerCapture ??= () => {}
  Element.prototype.scrollIntoView ??= () => {}
})

afterEach(cleanup)

type Role = 'admin' | 'member' | 'viewer'
const ROLES: SelectOption<Role>[] = [
  { value: 'admin', label: 'Admin', description: 'Changes settings, members and billing.' },
  { value: 'member', label: 'Member', description: 'Reviews builds.' },
  { value: 'viewer', label: 'Viewer', description: 'Sees builds.' },
]

function Picker({ onChange = () => {}, disabled }: { onChange?: (r: Role) => void; disabled?: boolean }) {
  const [role, setRole] = useState<Role>('member')
  return (
    <Select
      aria-label="Role"
      value={role}
      options={ROLES}
      disabled={disabled}
      onValueChange={(r) => {
        setRole(r)
        onChange(r)
      }}
    />
  )
}

const trigger = () => screen.getByRole('combobox', { name: 'Role' })
const key = (el: Element, k: string) => act(() => void fireEvent.keyDown(el, { key: k }))
/** A key pressed where the focus is, then a moment for Radix, which moves the focus after a timeout. */
async function press(k: string) {
  key(document.activeElement!, k)
  await act(async () => {
    await new Promise((r) => setTimeout(r, 20))
  })
  return document.activeElement as HTMLElement
}
/** Opens the list from the trigger; Radix places it and focuses the chosen option. Returns the focused option. */
async function open(k = 'Enter') {
  act(() => trigger().focus())
  return press(k)
}
const chosen = (o: HTMLElement) => o.getAttribute('data-state')

describe('Select', () => {
  it('is a combobox named by its label, showing the chosen option without its description', () => {
    render(<Picker />)
    expect(trigger().textContent).toBe('Member')
    expect(trigger().getAttribute('aria-expanded')).toBe('false')
    expect(trigger().className).toBe('select')
    expect(screen.queryByRole('listbox')).toBeNull()
  })

  it('opens on Enter with every option and its description, the chosen one marked', () => {
    render(<Picker />)
    key(trigger(), 'Enter')
    expect(screen.getByRole('listbox')).toBeTruthy()
    const options = screen.getAllByRole('option')
    expect(options.map((o) => o.textContent)).toEqual([
      'AdminChanges settings, members and billing.',
      'MemberReviews builds.',
      'ViewerSees builds.',
    ])
    expect(options.map(chosen)).toEqual(['unchecked', 'checked', 'unchecked'])
  })

  // An option is named as it reads: its label, then its description, a space between them. Named by its label alone,
  // axe's label-content-name-mismatch fails an open list (Fleetlayer's policy run, 11 Dec 2026).
  it('names each option by its label and description', () => {
    render(<Picker />)
    key(trigger(), 'Enter')
    expect(screen.getByRole('option', { name: 'Admin Changes settings, members and billing.' })).toBeTruthy()
    expect(screen.getAllByRole('option').map((o) => o.getAttribute('aria-labelledby')?.split(' ').length)).toEqual([2, 2, 2])
  })

  it('names an option without a description by its label', () => {
    render(
      <Select aria-label="Theme" value="light" options={[{ value: 'light', label: 'Light' }, { value: 'dark', label: 'Dark' }]} onValueChange={() => {}} />,
    )
    key(screen.getByRole('combobox', { name: 'Theme' }), 'Enter')
    expect(screen.getAllByRole('option').map((o) => o.getAttribute('aria-labelledby'))).not.toContain(null)
    expect(screen.getByRole('option', { name: 'Dark' })).toBeTruthy()
  })

  it('moves with the arrows and picks with Enter', async () => {
    const onChange = vi.fn()
    render(<Picker onChange={onChange} />)
    // It opens on the chosen option; one down is the next.
    expect((await open('ArrowDown')).textContent).toBe('MemberReviews builds.')
    expect((await press('ArrowDown')).textContent).toBe('ViewerSees builds.')
    await press('Enter')
    expect(onChange).toHaveBeenCalledWith('viewer')
    expect(screen.queryByRole('listbox')).toBeNull()
    expect(trigger().textContent).toBe('Viewer')
  })

  it('jumps to an option by typing its first letters', async () => {
    const onChange = vi.fn()
    render(<Picker onChange={onChange} />)
    await open()
    expect((await press('a')).textContent).toBe('AdminChanges settings, members and billing.')
    await press('Enter')
    expect(onChange).toHaveBeenCalledWith('admin')
  })

  it('closes on Escape without changing anything', async () => {
    const onChange = vi.fn()
    render(<Picker onChange={onChange} />)
    await open()
    await press('ArrowDown')
    await press('Escape')
    expect(screen.queryByRole('listbox')).toBeNull()
    expect(onChange).not.toHaveBeenCalled()
    expect(trigger().textContent).toBe('Member')
  })

  it('lines the list up with the end of the trigger when asked', () => {
    render(<Select aria-label="Role" align="end" value="member" onValueChange={() => {}} options={ROLES} />)
    key(trigger(), 'Enter')
    expect(screen.getByRole('listbox').closest('[data-align]')?.getAttribute('data-align')).toBe('end')
  })

  it("doesn't open while disabled", () => {
    render(<Picker disabled />)
    expect((trigger() as HTMLButtonElement).disabled).toBe(true)
    key(trigger(), 'Enter')
    expect(screen.queryByRole('listbox')).toBeNull()
  })

  it('takes a label through its id, and the small size', () => {
    render(
      <>
        <label htmlFor="renderer">PDF renderer</label>
        <Select
          id="renderer"
          size="sm"
          value="pdfbox"
          onValueChange={() => {}}
          options={[
            { value: 'pdfbox', label: 'PDFBox' },
            { value: 'mutool', label: 'mutool' },
          ]}
        />
      </>,
    )
    const box = screen.getByRole('combobox', { name: 'PDF renderer' })
    expect(box.className).toBe('select select-sm')
    expect(box.textContent).toBe('PDFBox')
  })

  it('works inside a Tooltip, which describes it, and says when it is open', async () => {
    render(
      <Tooltip content="How the changed regions are marked.">
        <Select aria-label="Role" value="member" onValueChange={() => {}} options={ROLES} />
      </Tooltip>,
    )
    act(() => trigger().focus())
    expect(screen.getByRole('tooltip').textContent).toBe('How the changed regions are marked.')
    await open()
    expect(screen.getByRole('listbox')).toBeTruthy()
    // select.css styles the open trigger on aria-expanded: the Tooltip sets the trigger's data-state to its own.
    // While the list is open, Radix hides the rest of the page from screen readers, the trigger included.
    expect(screen.getByRole('combobox', { name: 'Role', hidden: true }).getAttribute('aria-expanded')).toBe('true')
  })
})
