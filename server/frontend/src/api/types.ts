// Shapes of the `/api/ui` and `/auth` JSON responses. Kept by hand, next to the server's `controllers/ui.rs`.

export type Providers = { github: boolean; dev_login: boolean }

export type Role = 'owner' | 'admin' | 'member' | string

export type OrgSummary = { slug: string; name: string; role: Role; credits_balance: number }

export type Me = {
  user: { name: string; email: string; github_login: string | null; avatar_url: string | null }
  organizations: OrgSummary[]
}

export type BuildState = 'receiving' | 'processing' | 'completed' | 'failed'
export type ReviewState = 'none' | 'pending' | 'approved' | 'rejected' | 'auto_approved'
export type Conclusion = 'unchanged' | 'changes' | 'failed' | null

export type Stats = {
  total: number
  unchanged: number
  changed: number
  added: number
  removed: number
  ignored: number
  failed: number
  pending: number
}

export type BuildSummary = {
  number: number
  name: string
  branch: string
  commit_sha: string
  pr_number: number | null
  mode: 'ci' | 'local'
  state: BuildState
  review_state: ReviewState
  conclusion: Conclusion
  stats: Stats
  summary: string | null
  created_at: string
}

export type Transaction = {
  amount: number
  balance_after: number
  kind: string
  reference: string
  created_at: string
}

export type Org = OrgSummary & {
  projects: { slug: string; name: string; last_build: BuildSummary | null }[]
  transactions: Transaction[]
}

export type CiMode = 'review' | 'strict' | 'wait'
export type Renderer = 'pdfbox' | 'mutool'

export type ProjectSettings = {
  slug: string
  name: string
  github_repo: string | null
  github_installation_id: number | null
  default_branch: string
  ci_mode: CiMode
  renderer: Renderer
  dpi: number
  threshold: number
  ignore_anti_aliasing: boolean
  ai_summaries: boolean
}

export type Token = { id: number; name: string; prefix: string; last_used_at: string | null; created_at: string }

export type ProjectData = { project: ProjectSettings; builds: BuildSummary[]; tokens: Token[] }

export type SnapshotState = 'unchanged' | 'changed' | 'added' | 'removed' | 'ignored' | 'failed' | 'pending'
export type SnapshotReview = 'approved' | 'rejected' | null
export type SnapshotKind = 'document' | 'image' | 'text'

export type SnapshotRow = {
  id: string
  name: string
  platform: string
  kind: SnapshotKind
  state: SnapshotState
  review: SnapshotReview
  summary: string | null
  error: string | null
  pages: number
  changed_pages: number
  thumbnail_url: string | null
}

export type BuildDetail = BuildSummary & { base_build_number: number | null; ci_mode: CiMode; error: string | null }

export type BuildData = { build: BuildDetail; snapshots: SnapshotRow[] }

export type Region = { x: number; y: number; width: number; height: number }

export type DiffResult = {
  width: number
  height: number
  size_changed: boolean
  changed_pixels: number
  changed_fraction: number
  anti_aliased_pixels: number
  regions: Region[]
  fingerprint: string
}

export type PageOp = 'unchanged' | 'changed' | 'inserted' | 'removed'
export type PageState = 'unchanged' | 'changed' | 'ignored' | 'variant' | 'within_threshold'

export type TextLine = { tag: '+' | '-' | ' '; text: string }

export type PageRow = {
  position: number
  op: PageOp
  state: PageState
  head_index: number | null
  base_index: number | null
  head_url: string | null
  base_url: string | null
  overlay_url: string | null
  diff: DiffResult | null
  text_diff: TextLine[]
}

export type MovedLine = { text: string; from_page: number; to_page: number }

export type SnapshotData = {
  snapshot: {
    id: string
    name: string
    platform: string
    kind: SnapshotKind
    state: SnapshotState
    review: SnapshotReview
    summary: string | null
    error: string | null
    meta: Record<string, unknown>
  }
  pages: PageRow[]
  moved_lines: MovedLine[]
}

export type Pack = { id: string; credits: number; price_cents: number }
export type PacksData = { packs: Pack[]; stripe_enabled: boolean }
