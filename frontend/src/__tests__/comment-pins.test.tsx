import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { CommentButton, CommentHint, CommentsProvider, PageThreads } from '../components/Comments'
import { PageImages } from '../components/PageImages'
import type { PageRow } from '../api/types'

// Both images are 800×1600 pixels, and jsdom lays every element out as a 400×800 box at the origin: a press at
// (100, 200) is a quarter of the way across and down, so the comment's pixels are (200, 400) on whichever image it goes on.
const page: PageRow = {
  position: 0,
  op: 'changed',
  state: 'changed',
  head_index: 0,
  base_index: 0,
  head_url: 'https://blobs.test/head.png',
  base_url: 'https://blobs.test/base.png',
  overlay_url: 'https://blobs.test/diff.png',
  expired: false,
  base_size: [800, 1600],
  head_size: [800, 1600],
  diff: null,
  text_diff: [],
}

beforeEach(() => {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
    left: 0, top: 0, right: 400, bottom: 800, width: 400, height: 800, x: 0, y: 0, toJSON: () => ({}),
  } as DOMRect)
  // jsdom has no pointer capture.
  Element.prototype.setPointerCapture = () => {}
  Element.prototype.hasPointerCapture = () => false
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

function view(mode: 'side' | 'diff' | 'slider' | 'base' | 'head') {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <CommentsProvider
        org="acme"
        project="web"
        build={3}
        snapshotId="s1"
        threads={[]}
        compared={{ kind: 'baseline' }}
        previousBuild={null}
        showPrevious={() => {}}
        canComment
        canResolve
      >
        <CommentButton page={0} />
        <CommentHint page={0} extra="It goes on the image where you press." />
        <PageImages page={page} mode={mode} highlight="off" onExpired={() => {}} name="dashboard/390-light" kind="image" />
        <PageThreads page={0} />
      </CommentsProvider>
    </QueryClientProvider>,
  )
}

/** Turn comment mode on, press and release at (100, 200) on `layer`, and return where the draft pin landed. */
function comment(container: HTMLElement, layer: Element) {
  fireEvent.pointerDown(layer, { clientX: 100, clientY: 200, button: 0, pointerId: 1 })
  fireEvent.pointerUp(layer, { clientX: 100, clientY: 200, pointerId: 1 })
  const pin = container.querySelector('.pin[data-draft]')
  expect(pin, 'a draft pin').toBeTruthy()
  const point = pin!.closest('.pin-point') as HTMLElement
  return { pin: pin!, left: point.style.left, top: point.style.top, text: container.querySelector('.composer')?.textContent ?? '' }
}

const placing = (container: HTMLElement) => [...container.querySelectorAll('.pins[data-placing]')]

describe('comment pins in each view mode', () => {
  it('side by side: on the image pressed', () => {
    const { container, getByRole } = view('side')
    fireEvent.click(getByRole('button', { name: /comment/i }))
    const layers = placing(container)
    expect(layers).toHaveLength(2)
    const at = comment(container, layers[0])
    expect(at.text).toContain('A point on the old image')
    expect([at.left, at.top]).toEqual(['25%', '25%'])
  })

  it('diff: on this build, in its pixels', () => {
    const { container, getByRole } = view('diff')
    fireEvent.click(getByRole('button', { name: /comment/i }))
    // The base side's layer is under the head side's, which takes the press.
    const layers = placing(container)
    const head = layers.find((l) => l.closest('[data-side]')?.getAttribute('data-side') === 'head')!
    expect(head).toBe(layers[layers.length - 1])
    const at = comment(container, head)
    expect(at.text).toContain('A point on the new image')
    expect(at.pin.closest('[data-side]')?.getAttribute('data-side')).toBe('head')
    expect([at.left, at.top]).toEqual(['25%', '25%'])
  })

  it("slider: each side's layer covers its side of the divider, and a press there doesn't move it", () => {
    const { container, getByRole } = view('slider')
    fireEvent.click(getByRole('button', { name: /comment/i }))
    const layer = (side: string) => container.querySelector(`.pins-layer[data-side="${side}"]`) as HTMLElement
    // Divider at 50%: the old image's pins left of it, the new image's from it on (a press on the line is new).
    expect(layer('base').style.clipPath).toBe('inset(0 50% 0 0)')
    expect(layer('head').style.clipPath).toBe('inset(0 0 0 50%)')

    const slider = getByRole('slider')
    const at = comment(container, layer('base').querySelector('.pins')!)
    expect(at.text).toContain('A point on the old image')
    expect([at.left, at.top]).toEqual(['25%', '25%'])
    expect(slider.getAttribute('aria-valuenow')).toBe('50')

    // The handle still drags the divider, and so do the arrow keys.
    fireEvent.pointerDown(container.querySelector('.slider-handle')!, { clientX: 300, button: 0, pointerId: 2 })
    expect(slider.getAttribute('aria-valuenow')).toBe('75')
    fireEvent.keyDown(slider, { key: 'ArrowLeft' })
    expect(slider.getAttribute('aria-valuenow')).toBe('73')
    expect(layer('head').style.clipPath).toBe('inset(0 0 0 73%)')
  })

  it('slider without comment mode: a press anywhere moves the divider, and a drag follows', () => {
    const { container, getByRole } = view('slider')
    const slider = getByRole('slider')
    fireEvent.pointerDown(container.querySelector('.slider-img')!, { clientX: 40, button: 0, pointerId: 1 })
    expect(slider.getAttribute('aria-valuenow')).toBe('10')
    fireEvent.pointerMove(slider, { clientX: 200, pointerId: 1 })
    expect(slider.getAttribute('aria-valuenow')).toBe('50')
    fireEvent.pointerUp(slider, { pointerId: 1 })
    fireEvent.pointerMove(slider, { clientX: 300, pointerId: 1 })
    expect(slider.getAttribute('aria-valuenow')).toBe('50')
    expect(container.querySelector('input[type="range"]')).toBeNull()
  })

  it.each(['base', 'head'] as const)('%s view: on the image shown', (mode) => {
    const { container, getByRole } = view(mode)
    fireEvent.click(getByRole('button', { name: /comment/i }))
    const layers = placing(container)
    expect(layers).toHaveLength(1)
    const at = comment(container, layers[0])
    expect(at.text).toContain(mode === 'base' ? 'A point on the old image' : 'A point on the new image')
    expect([at.left, at.top]).toEqual(['25%', '25%'])
  })

  it('shows the hint while commenting, in a place held for it all along (sc-11140)', () => {
    const { container, getByRole } = view('side')
    const hint = 'Click for a point, drag for an area. It goes on the image where you press.'
    // Before: the live region is empty, and an unseen copy of the hint holds its space.
    expect(getByRole('status').textContent).toBe('')
    expect(container.querySelector('.comment-hint-sizer')?.textContent).toBe(hint)
    const button = getByRole('button', { name: /comment/i })
    fireEvent.click(button)
    expect(getByRole('status').textContent).toBe(hint)
    // The button keeps its words; pressed says it's on.
    expect(button.textContent).toBe(' Comment')
    expect(button.getAttribute('aria-pressed')).toBe('true')
  })
})
