import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useState } from 'react'
import { CommentsProvider } from '../components/Comments'
import { OnionOpacity, PageImages } from '../components/PageImages'
import { OpacityPick } from '../components/Onion'
import { ViewModes } from '../components/ViewModes'
import type { PageRow } from '../api/types'
import type { SnapshotMode } from '../lib/snapshotModes'

const page: PageRow = {
  position: 0,
  op: 'changed',
  state: 'changed',
  head_index: 0,
  base_index: 0,
  head_url: 'https://blobs.test/head.png',
  base_url: 'https://blobs.test/base.png',
  overlay_url: 'https://blobs.test/overlay.png',
  expired: false,
  base_size: [800, 600],
  head_size: [800, 600],
  diff: {
    width: 800,
    height: 600,
    size_changed: false,
    changed_pixels: 400,
    changed_fraction: 0.001,
    anti_aliased_pixels: 0,
    regions: [{ x: 10, y: 10, width: 20, height: 20 }],
    fingerprint: 'f',
    masked: [],
    masked_pixels: 0,
  },
  text_diff: [],
}

afterEach(cleanup)

function Harness({ mode }: { mode: SnapshotMode }) {
  const [opacity, setOpacity] = useState(50)
  return (
    <OnionOpacity.Provider value={{ opacity, setOpacity }}>
      <OpacityPick />
      <PageImages page={page} mode={mode} highlight="boxes" onExpired={() => {}} name="web/home" kind="image" />
    </OnionOpacity.Provider>
  )
}

function view(mode: SnapshotMode) {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <CommentsProvider org="acme" project="web" build={3} snapshotId="s1" threads={[]} compared={{ kind: 'baseline' }}
        previousBuild={null} showPrevious={() => {}} canComment canResolve>
        <Harness mode={mode} />
      </CommentsProvider>
    </QueryClientProvider>,
  )
}

// sc-12364: the onion skin blends the two images and nothing else. No markers or labels are drawn on the image.
describe('the onion skin', () => {
  it('shows this build over the baseline at the opacity the control sets', () => {
    const { container } = view('onion')
    const top = container.querySelector<HTMLElement>('.onion-stage .slider-top')!
    expect(top.style.opacity).toBe('0.5')
    expect(screen.getByText('50%')).toBeTruthy()
    fireEvent.change(screen.getByLabelText('Opacity'), { target: { value: '30' } })
    expect(top.style.opacity).toBe('0.3')
    expect(screen.getByText('30%')).toBeTruthy()
  })

  it('draws no regions, pins or divider over the images', () => {
    const { container } = view('onion')
    expect(container.querySelectorAll('.onion-stage img')).toHaveLength(2)
    expect(container.querySelector('.region')).toBeNull()
    expect(container.querySelector('.pins')).toBeNull()
    expect(container.querySelector('.slider-line, .slider-handle, [role="slider"]')).toBeNull()
  })

  it("leaves the slider a divider, with no fade of its own", () => {
    const { container } = view('slider')
    expect(container.querySelector('.slider-line')).toBeTruthy()
    expect(container.querySelector('.region')).toBeTruthy()
    expect(screen.queryByRole('radiogroup', { name: 'Slider style' })).toBeNull()
  })

  it('is the sixth view mode, on key 6', () => {
    render(<ViewModes mode="onion" setMode={() => {}} />)
    const modes = screen.getAllByRole('radio')
    expect(modes).toHaveLength(6)
    expect(modes[5].textContent).toBe('Onion skin6')
    expect(modes[5].getAttribute('aria-checked')).toBe('true')
  })
})
