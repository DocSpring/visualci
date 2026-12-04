// Types for src/__tests__/blog.test.ts.
export type Post = {
  slug: string
  title: string
  description: string
  date: string
  day: string
  time: number
  author: string
  image: string | null
  draft: boolean
  body: string
}
export function parsePost(slug: string, source: string): Post
export function loadPosts(options?: { drafts?: boolean }): Promise<Post[]>
export function sortPosts(posts: Post[]): Post[]
export function postMetaHtml(post: Post): string
export function postJsonLd(post: Post): string
export function atomFeed(posts: Post[], htmlBySlug: Map<string, string>): string
export function postOgImage(post: Post): string
export function postOgLine(post: Post): string
