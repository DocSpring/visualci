import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { CommentsProvider } from '../components/Comments'
import { PageImages } from '../components/PageImages'
import type { PageRow } from '../api/types'

const page: PageRow = {
  position: 0,
  op: 'unchanged',
  state: 'unchanged',
  head_index: 0,
  base_index: 0,
  head_url: 'https://blobs.test/head.png',
  base_url: 'https://blobs.test/base.png',
  overlay_url: null,
  expired: false,
  base_size: [800, 1600],
  head_size: [800, 1600],
  diff: null,
  text_diff: [],
}

afterEach(cleanup)

function view(pdfChanged: boolean) {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false, retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <CommentsProvider org="acme" project="web" build={3} snapshotId="s1" threads={[]} compared={{ kind: 'baseline' }}
        previousBuild={null} showPrevious={() => {}} canComment canResolve>
        <PageImages page={page} pdfChanged={pdfChanged} mode="side" highlight="off" onExpired={() => {}} name="scans/a" kind="pdf" />
      </CommentsProvider>
    </QueryClientProvider>,
  )
}

// A page whose PDF changed but draws the same pixels shows as unchanged, and its pill says what differed ("text
// changed", "same pixels"): a "No changes" caption over its image would contradict it.
describe('an unchanged page', () => {
  it('says "No changes" over its image', () => {
    expect(view(false).container.querySelector('figcaption')?.textContent).toBe('No changes')
  })
  it('has no caption when its PDF changed but its pixels are the same', () => {
    const { container } = view(true)
    expect(container.querySelector('figure img')).toBeTruthy()
    expect(container.querySelector('figcaption')).toBeNull()
  })
})
