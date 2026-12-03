import { describe, expect, it } from 'vitest'
import { TextSnapshot, textHunks } from '../components/TextSnapshot'
import type { SnapshotData, TextLine } from '../api/types'
import { renderStatic } from './render'

function data(over: { state?: SnapshotData['snapshot']['state']; lines: TextLine[]; text?: Partial<NonNullable<SnapshotData['text']>> }): SnapshotData {
  return {
    snapshot: {
      id: '00000000-0000-4000-8000-000000000001',
      name: 'api/orders.json',
      platform: '',
      kind: 'text',
      format: 'json',
      state: over.state ?? 'changed',
      review: null,
      error: null,
      meta: {},
    },
    pages: [
      {
        position: 0, op: 'changed', state: 'changed', head_index: 0, base_index: 0,
        head_url: null, base_url: null, overlay_url: null, expired: false, diff: null, text_diff: over.lines,
      },
    ],
    moved_lines: [],
    text: {
      format: 'json', base_lines: 9, head_lines: 9, json_changes: [], json_changes_truncated: false, note: null,
      base: null, head: null,
      ...over.text,
    },
  }
}

function view(d: SnapshotData, full = false) {
  const lines = d.pages[0].text_diff
  const { hunks, trailing } = textHunks(lines, d.text!.head_lines)
  return renderStatic(
    <TextSnapshot
      data={d}
      hunks={hunks}
      trailing={trailing}
      full={full}
      loadingFull={false}
      onToggleFull={() => {}}
      active={0}
      hunkRef={() => {}}
    />,
  )
}

const changedLines: TextLine[] = [
  { tag: ' ', text: '  "orders": [', base_line: 2, head_line: 2 },
  { tag: '-', text: '    { "id": "ord_1001", "status": "paid", "total": 6500 },', base_line: 3 },
  { tag: '+', text: '    { "currency": "USD", "id": "ord_1001", "status": "paid", "total": 6500 },', head_line: 3 },
  { tag: ' ', text: '  ],', base_line: 4, head_line: 4 },
  { tag: '-', text: '  "status": "pending"', base_line: 7 },
  { tag: '+', text: '  "status": "refunded"', head_line: 7 },
]

describe('TextSnapshot', () => {
  it('JSON changes by path, with folded hunks', () => {
    expect(
      view(
        data({
          lines: changedLines,
          text: {
            json_changes: [
              { path: 'orders[0].currency', op: 'added', after: '"USD"' },
              { path: 'orders[1].status', op: 'changed', before: '"pending"', after: '"refunded"' },
              { path: 'has_more', op: 'removed', before: 'false' },
            ],
          },
        }),
      ),
    ).toMatchSnapshot()
  })

  it('every line shown', () => {
    expect(view(data({ lines: changedLines }), true)).toMatchSnapshot()
  })

  it('a new snapshot', () => {
    const lines: TextLine[] = [
      { tag: '+', text: 'Usage: acme <command>', head_line: 1 },
      { tag: '+', text: '  login     Sign in', head_line: 2 },
    ]
    expect(view(data({ state: 'added', lines, text: { format: 'text', base_lines: 0, head_lines: 2 } }))).toMatchSnapshot()
  })

  it('no differences after normalizing', () => {
    const json = '{\n  "id": 1042,\n  "items": [\n    "Desk lamp",\n    "Notebook"\n  ],\n  "status": "paid",\n  "total": 65\n}'
    expect(view(data({ state: 'unchanged', lines: [], text: { note: 'Compared with keys sorted.', base: json, head: json } }))).toMatchSnapshot()
  })

  it('removed', () => {
    expect(view(data({ state: 'removed', lines: changedLines }))).toMatchSnapshot()
  })
})

describe('textHunks', () => {
  it('splits where line numbers jump and counts the unchanged tail', () => {
    expect(textHunks(changedLines, 9)).toMatchSnapshot()
  })
})
