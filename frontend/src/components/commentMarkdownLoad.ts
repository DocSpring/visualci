import type { SnapshotData } from '../api/types'

/** The comments' Markdown (react-markdown, 118 KB): loaded once, not with every page. */
export const loadCommentMarkdown = () => import('./CommentMarkdown')

/** A snapshot read with threads starts the Markdown loading, so it's there by the time the comments draw. */
export function withCommentMarkdown(data: SnapshotData): SnapshotData {
  if (data.threads?.length) void loadCommentMarkdown()
  return data
}
