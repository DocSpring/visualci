import { beforeAll, describe, expect, it, vi } from 'vitest'
import { act, fireEvent, render, screen, within } from '@testing-library/react'
import { MaskedAreas } from '../components/MaskedAreas'
import type { DiffResult } from '../api/types'

// jsdom has no ResizeObserver, which Radix's positioning uses to follow its anchor.
beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
})

const diff = (masked: DiffResult['masked']): DiffResult => ({
  width: 400,
  height: 800,
  size_changed: false,
  changed_pixels: 0,
  changed_fraction: 0,
  anti_aliased_pixels: 0,
  regions: [],
  fingerprint: '',
  masked,
  masked_pixels: 12,
})

describe('masked areas', () => {
  it('hatches each masked area where it is on the image', () => {
    const { container } = render(
      <MaskedAreas
        diff={diff([
          { x: 0, y: 650, width: 400, height: 150 },
          { x: 0, y: 0, width: 100, height: 40 },
        ])}
      />,
    )
    const areas = [...container.querySelectorAll<HTMLElement>('.masked-areas .masked-area')]
    expect(areas).toHaveLength(2)
    expect(areas[0].style.cssText).toBe('left: 0%; top: 81.25%; width: 100%; height: 18.75%;')
    expect(areas[1].style.cssText).toBe('left: 0%; top: 0%; width: 25%; height: 5%;')
    expect(container.firstElementChild?.getAttribute('aria-hidden')).toBe('true')
  })

  it('names the pattern behind an area a PDF text pattern made, and only there, when its button is focused', () => {
    const { container } = render(
      <MaskedAreas
        diff={{
          ...diff([
            { x: 0, y: 650, width: 400, height: 150 },
            { x: 40, y: 20, width: 60, height: 12 },
          ]),
          masked_labels: ['', '\\d{2}:\\d{2}'],
        }}
      />,
    )
    const areas = [...container.querySelectorAll<HTMLElement>('.masked-area')]
    expect(areas[0].getAttribute('aria-hidden')).toBe('true')
    expect(areas[0].querySelector('button')).toBeNull()
    expect(container.firstElementChild?.hasAttribute('aria-hidden')).toBe(false)
    const button = screen.getByRole('button', { name: 'Masked text' })
    expect(areas[1].contains(button)).toBe(true)
    expect(screen.queryByRole('tooltip')).toBeNull()
    act(() => button.focus())
    expect(screen.getByRole('tooltip').textContent).toBe('Masked text: \\d{2}:\\d{2}')
  })

  it("keeps a click on a pattern's hint from reaching the image under it, which zooms on a click", () => {
    const zoom = vi.fn()
    const { container } = render(
      <span onClick={zoom}>
        <MaskedAreas diff={{ ...diff([{ x: 40, y: 20, width: 60, height: 12 }]), masked_labels: ['0x[0-9a-f]+'] }} />
      </span>,
    )
    fireEvent.click(within(container).getByRole('button', { name: 'Masked text' }))
    expect(zoom).not.toHaveBeenCalled()
  })

  it('draws nothing without masked areas or a diff', () => {
    expect(render(<MaskedAreas diff={diff([])} />).container.innerHTML).toBe('')
    expect(render(<MaskedAreas diff={null} />).container.innerHTML).toBe('')
  })
})
