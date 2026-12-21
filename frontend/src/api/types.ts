// Shapes of the `/api/ui` and `/auth` JSON responses. Kept by hand, next to the server's `controllers/ui.rs`.
import type { CreditPack, ProjectUsage, Usage } from './usage-types'
import type { ApprovedElsewhere, Composed, MovedLine, Rejected } from './hint-types'
export type { ApprovedElsewhere, MovedLine } from './hint-types'
import type { BuildNote, Thread } from './thread-types'
export type { Anchor, BuildNote, Thread } from './thread-types'
import type { ProjectSettings } from './project-settings-types'
import type { MailHold } from './mailHold'

export type Providers = { forges: string[]; dev_login: boolean }

/** admin: settings, projects, tokens, billing, members · member: send builds, review · read: look only. */
export type Role = 'admin' | 'member' | 'read'

/** Where a membership came from: a forge (`github`, `gitlab`: following repository permission), an invitation, staff, or making the organization. */
export type MemberSource = 'github' | 'gitlab' | 'forgejo' | 'invite' | 'staff' | 'created'

export type Identity = { forge: string; login: string }

export type Member = {
  id: string
  name: string
  email: string
  avatar_url: string | null
  login: string | null
  identities: Identity[]
  role: Role
  source: MemberSource
  synced_at: string | null
  since: string
}

export type Invitation = { id: string; invitee: string; role: Role; created_at: string }

export type Plan = {
  id: 'free' | 'team'
  name: string
  price_cents: number
  included_credits: number
  credit_packs: boolean
}

export type OrgSummary = {
  slug: string
  name: string
  role: Role
  plan: { id: string; name: string }
  /** Every project is open source, so the open source pool pays for its builds (domain/quotas.rs). */
  open_source_only?: boolean
}

export type Me = {
  user: { name: string; email: string; login: string | null; identities: Identity[]; avatar_url: string | null }
  /** Forges this server can sign in with (`github`). */
  forges: string[]
  organizations: OrgSummary[]
  /** Invitations waiting for this person to accept or decline. */
  invitations?: PendingInvitation[]
  /** Staff (users.staff): can read customers' feedback. */
  staff?: boolean
  /** Whether an owner this person sees holds cigen passes: the account menu links to them then. */
  cigen_passes?: boolean
  /** Ask "How did you hear about VisualCI?" (once, after sign-up). */
  heard_about_pending?: boolean
  heard_about_options?: HeardAboutOption[]
  /** Emails this person can turn off. */
  notifications: Notifications
  /** Mail to their address bounced or was paused: null when nothing's held. */
  mail_hold?: MailHold | null
}

/** An invitation to an organization, waiting for the signed-in person's answer. */
export type PendingInvitation = {
  id: string
  organization: { slug: string; name: string }
  role: 'admin' | 'member' | 'read'
  invited_by: string | null
  created_at: string
}

/** Emails people can turn off; security emails, billing problems and running out of credits always go. */
export type Notifications = { low_credits: boolean; receipts: boolean; review_waiting: boolean }

/** One email template rendered with sample data (staff preview). */
/** A failed email nobody has retried or dismissed: /status pages until it's resolved. */
export type FailedEmail = {
  id: number
  kind: string
  recipient: string
  org: string | null
  attempts: number
  last_error: string | null
  created_at: string
  failed_at: string
}
export type EmailPreview = { label: string; kind: string; subject: string; text: string; html: string; can_turn_off: boolean }

export type HeardAboutOption = { key: string; label: string; short_label: string; detail_label: string | null }

export type SetupStepKey =
  | 'install_github_app'
  | 'add_gitlab_project'
  | 'add_forgejo_project'
  | 'connect_agent'
  | 'add_to_ci'
  | 'review_changes'

/** An installation of the VisualCI GitHub App the signed-in person can reach. */
export type InstallationOffer = {
  installation_id: string
  account_login: string
  account_type: 'User' | 'Organization' | string
  /** The organization it's set up for; null until someone sets it up. */
  organization: string | null
}

/** What setting an installation up did: the organization it's set up for. It makes no projects: people pick them. */
export type InstallationSetUp = {
  installation_id: string
  account_login: string
  organization: string
  organization_created: boolean
  note: string | null
  /** Where to go next (the repository picker). Only in the API's answer. */
  landing?: string
}

/** A repository in the picker: what the person can reach through one of the organization's installations. */
export type PickerRepository = {
  installation_id: string
  repository_id: string
  full_name: string
  permission: 'read' | 'triage' | 'write' | 'maintain' | 'admin'
  private: boolean
  archived: boolean
  /** Maintained (or administered), not archived and not a project here yet. */
  can_add: boolean
  /** The project already linked to it here. */
  project: string | null
}

/** A pick of repositories being made into projects in the background, and how far it's got. */
export type RepositoryImport = {
  id: number
  total: number
  linked: { project: string; repository: string }[]
  skipped: { repository: string; reason: string }[]
  finished: boolean
  error: string | null
}

/** How the listing after the person's last GitHub sign-in is going: until `done`, what the one before listed. */
export type GithubSync = 'done' | 'syncing' | 'sign_in_again' | 'failed'

/** A page of the repository picker. */
export type RepositoryPicker = {
  repositories: PickerRepository[]
  total: number
  page: number
  per_page: number
  query: string
  /** Each installation: the last sign-in's count of its repositories (`total` null: uncounted); `selected`: picked on GitHub. */
  /** `settings_url`: the App's settings on GitHub, where its repositories are chosen. */
  installations: { installation_id: string; account_login: string; settings_url: string; listed: number; total: number | null; selected: boolean }[]
  running: RepositoryImport | null
  sync: GithubSync
  /** How a search reached the repositories the sign-in didn't list: see `PickerSearch`. */
  search: PickerSearch
}

/** `local`: listed in full, no GitHub call; `github`: GitHub searched too; the rest (`sign_in_again`: token expired): not searched. */
export type PickerSearch = 'local' | 'github' | 'rate_limited' | 'sign_in_again' | 'unavailable'

/** The "Set up VisualCI" checklist: each step ticks itself from what happened. */
export type Setup = {
  steps: { key: SetupStepKey; done: boolean }[]
  next: SetupStepKey | null
  /** A build has been reviewed. */
  complete: boolean
  /** Whether it shows: an admin's choice, else until it's complete. */
  shown: boolean
  /** Where to install the GitHub App. */
  install_url: string
  /** The person's installations of the App. */
  installations: InstallationOffer[]
  /** The installations set up for this organization, with what their last set-up did. */
  github: { installation_id: string; account_login: string; result: InstallationSetUp | null }[]
  /** How the listing after their last GitHub sign-in is going: `installations` waits for it. */
  github_sync: GithubSync
}

export type BuildState = 'receiving' | 'processing' | 'completed' | 'failed'
export type ReviewState = 'none' | 'pending' | 'approved' | 'rejected' | 'auto_approved' | 'superseded' | 'closed'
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
  /** The build's "visualci.yml" item (its settings could hide changes); not counted in `total`. */
  config: number
}

export type BuildSummary = {
  number: number
  name: string
  branch: string
  commit_sha: string
  pr_number: number | null
  /** A merge queue build: the pull request its branch (`gh-readonly-queue/…/pr-41-…`) was made for. */
  queued_pr?: number | null
  mode: 'ci' | 'local'
  /** `ci`, `local-mac`, `local-linux`: screenshots keep a baseline set per environment. */
  environment: string
  /** `{provider, job_url}` in CI; `{user, machine, dirty}` on a laptop. */
  environment_info?: { provider?: string; job_url?: string; user?: string; machine?: string; dirty?: boolean }
  state: BuildState
  review_state: ReviewState
  conclusion: Conclusion
  /** Why it failed: `timed_out` (nothing arrived in time), `aborted` (its CI job closed it), `out_of_credits`, `config_invalid`, `bundle_refused`, `gallery_untitled`, `worker_died` (VisualCI ran out of memory processing it), `stopped` (VisualCI's team stopped it). */
  error_code?: string | null
  stats: Stats
  created_at: string
  /** Pending, but a newer build of its branch waits in its place: that build's number. */
  replaced_by?: number | null
}

export type UsageEntry = {
  credits: number
  kind: string
  reference: string | null
  created_at: string
}

export type Org = Omit<OrgSummary, 'plan'> & {
  usage: Usage
  subscribed: boolean
  /** Where billing emails go instead of the admins (admins only). */
  billing_email: string | null
  projects: { slug: string; name: string; last_build: BuildSummary | null }[]
  history: UsageEntry[]
  usage_by_project: ProjectUsage[]
  setup: Setup
  members: Member[]
  /** Pending invitations; admins only. */
  invitations: Invitation[]
  /** The organization's self-managed GitLab instances. */
  gitlab_instances: GitlabInstance[]
  /** Whether this server can add them (it has a key to store their secrets with). */
  gitlab_instances_enabled: boolean
  /** The person's own organization, made at sign-up: they can't leave it. */
  personal: boolean
  /** Where the person's own access comes from. */
  source: MemberSource
  /** The settings a new project starts with. */
  /** `threshold` null: new projects start with the default for each snapshot's kind. */
  project_defaults: { threshold: number | null; comment_when_unchanged: boolean }
  /** The GitHub App's installations set up for it. */
  github_installations: GithubInstallation[]
}

export type GithubInstallation = {
  installation_id: string
  account_login: string
  /** `User` or `Organization`. */
  account_type: string
  suspended: boolean
  /** Repositories its projects link through it. */
  repositories: number
}

export type GitlabInstance = {
  id: string
  /** Which forge the server runs: GitLab, or Forgejo (and Gitea). */
  forge: 'gitlab' | 'forgejo'
  base_url: string
  client_id: string
  /** Where people sign in with it (a path on the app). */
  sign_in_url: string
  /** The callback URL its OAuth application needs. */
  callback_url: string
  created_at: string
}

export type CiMode = 'review' | 'strict' | 'wait'
/** Who approves: every member with Write except `cant_approve`, or only `approvers`. Admins always do. */
export type ApproversMode = 'except' | 'only'
export type Renderer = 'pdfbox' | 'mutool'

export type { ProjectSettings }

/** Values in text snapshots that change on every run, replaced with `[ignored]` before comparing. */
export type IgnoreRules = { json_paths: string[]; text_patterns: string[] }

/** Ignore rules for the snapshots whose names match a glob (`**`: all). The form edits the text parts, keeping the rest. */
export type ScopedIgnoreRule = IgnoreRules & { snapshots: string; region?: Partial<Record<'top' | 'bottom' | 'left' | 'right', number>>; rects?: Region[]; pdf_text_patterns?: string[] }

export type Token = { id: number; name: string; prefix: string; last_used_at: string | null; created_at: string }

export type ProjectData = {
  project: ProjectSettings
  builds: BuildSummary[]
  tokens: Token[]
  role: Role
  /** False for a visitor to a public project (the demo): builds only, no settings or tokens. */
  member?: boolean
  public?: boolean
  /** The repository the newest CI build came from, to suggest a link. */
  repository_seen_in_ci: string | null
  ci_build_seen?: boolean // false while every build was sent by hand: the page still offers CI
  /** Whether any build has had a PDF (the header shows PDF settings only then). */
  has_documents: boolean
  /** A GitLab project's webhook: its URL, and its secret for admins (null for others). */
  gitlab_webhook?: { url: string; secret: string | null } | null
  /** A Forgejo repository's webhook, and where an admin adds it in one click. */
  forgejo_webhook?: { url: string; secret: string | null; setup_url: string | null } | null
}

export type SnapshotState = 'unchanged' | 'changed' | 'added' | 'removed' | 'ignored' | 'failed' | 'pending'
export type SnapshotReview = 'approved' | 'rejected' | null
export type SnapshotKind = 'document' | 'image' | 'text'
/** How a text snapshot is normalized and compared. */
export type TextFormat = 'text' | 'json' | 'html'

export type SnapshotRow = {
  id: string
  name: string
  platform: string
  kind: SnapshotKind
  /** Screenshots: their environment's baseline set; '' for documents and text (shared). */
  environment?: string
  /** Set when it passed by exactly matching another environment's approved image. */
  matched_environment?: string | null
  /** Set when its baseline came from a local approval: "approved locally by nathan on macbook (local-mac)". */
  baseline_note?: string | null
  format: TextFormat | null
  lines_added: number | null
  lines_removed: number | null
  state: SnapshotState
  review: SnapshotReview
  error: string | null
  /** Documents drawn, but not quite as the PDF is written (form fields with a fallback appearance): one a line. */
  warning?: string
  /** The head's page count (the base's for a removed snapshot). */
  pages: number
  /** The base's page count: differs from `pages` when the document gained or lost pages. */
  base_pages: number
  changed_pages: number
  tolerated_pages: number
  not_compared_pages: number
  /** The change's size: the largest share of a page (or lines) changed, and how many pixels (or lines). Biggest first. */
  change: { fraction: number; amount: number } | null
  /** An unchanged snapshot that differs from its baseline only where a mask covers it, or within the threshold. */
  hidden?: 'masked' | 'within_threshold' | 'not_compared' | null
  /** Within `max_changed` (the limit, `200px` or `0.5%`): the changed pixels let through. Shown apart, never hidden. */
  within_tolerance?: number | null
  max_changed?: string | null
  /** The same new version was already approved in another build, on another branch or earlier on this one. A hint. */
  approved_elsewhere: ApprovedElsewhere | null
  /** Every changed region is exactly a change a merged pull request approved: "matches PR #8's approved change". */
  matches?: { build: number; branch: string; pr_number: number | null; label: string } | null
  /** A merge queue build's change its pull request approved in another version: "Not carried: main changed it since…". */
  not_carried?: { build: number; pr_number: number | null; reason: 'base' | 'queue' | 'steps' | 'version' | 'rejected'; label: string } | null
  /** A merge queue build's change settled as the sum of its pull requests' approved changes. */
  composed?: Composed | null
  /** A picture of other snapshots (visualci.yml `derived`): settled with them, waiting on them, or changed outside them. */
  derived?: { state: 'settled' | 'waiting' | 'outside' | 'moved'; label: string } | null
  /** This pull request build's change is the default branch's own unreviewed change: review it on main's build. */
  on_main_unreviewed?: boolean
  /** The base branch's newest approved build already has this change: the branch predates it, and a rebase drops it. */
  already_on_main?: { branch: string; build: number; label: string } | null
  thumbnail_url: string | null
  /** The thumbnail's average colour (`#rrggbb`), what its tile shows until it loads; null when not known yet. */
  thumbnail_color?: string | null
  /** Its content differed on another run of the commit, or flipped back and forth over recent builds: a hint only. */
  flaky: boolean
  /** It came out differently between runs of this commit: `runs` in the CLI's own runs, `rerun` in another build. */
  unstable?: 'runs' | 'rerun' | 'capture' | null
  /** The likely cause the two captures' pixels suggest, and what to change in the test (sc-12728). */
  unstable_fix?: string | null
  /** A change back to the content this earlier build had: a revert, or a flip the history can't tell from one. */
  same_as_build?: number
  /** Switches between two versions reviewers approved in turn: the build that last approved it (in place of flaky). */
  flip_of_build?: number
  /** The change group it's in: other snapshots of the build changed in exactly the same way (`change_groups`). */
  change_group?: string | null
}

/** Snapshots of a build that changed in exactly the same way, shown once and reviewed in one action. */
export type ChangeGroup = { id: string; count: number; unreviewed: number }

export type BuildDetail = BuildSummary & {
  /** `visualci review`'s run only: the references folder, whether the tree was dirty, and the files approving staged. */
  local?: { references: string; against: string; dirty: boolean; staged: string[] }
  /** The repository's forge and the build's pull (merge) request and commit pages there; null without a repository. */
  forge: { label: string; pr_url: string | null; commit_url: string | null } | null
  /** What the list of snapshots doesn't say ("No snapshots this run (inputs unchanged): baseline from #12"). */
  notes: string | null
  /** A pull request build's changes that are the default branch's own unreviewed ones ("3 changes are already on main and unreviewed (build #77)"). */
  inherited?: { build: number; branch: string; count: number; note: string } | null
  rejected?: Rejected | null
  /** "12 of these changes are already on main (build #3768): rebase to drop them.", or "…, approved there." once they are approved as main's. The rows say which. */
  already_on_main?: string | null
  /** The build whose results and reviews this one shows (review actions go to it), and why: `twin` (the same snapshots
   * as a push run beside it), `covered` (a rerun that sent nothing) or `behind` (sent nothing, behind it unapproved). */
  follows?: { build: number; kind: 'twin' | 'covered' | 'behind' | null } | null
  base_build_number: number | null
  /** Its change groups, the largest first: each one's snapshots changed in exactly the same way. */
  change_groups?: ChangeGroup[]
  ci_mode: CiMode
  error: string | null
  /** The visualci.yml the build was sent, as JSON; null when it had none. */
  config: Record<string, unknown> | null
  /** About the build: its settings (a ci_mode the file can't loosen, unmatched ignore rules) and how it was sent. */
  warnings?: string[]
  /** The branch's open review notes: they hold its changes, and "Resolve and approve" resolves them. */
  review_notes?: BuildNote[]
  /** A large suite's groups (sc-8868): those that matched their baselines were carried forward, not sent. */
  groups?: BuildGroups | null
}

/** A build's groups of snapshots, for a large suite that sent group hashes. */
export type BuildGroups = {
  manifest_matched: boolean
  unchanged_groups: number
  unchanged_snapshots: number
  same_as_build: number | null
  changed_groups: string[]
  unchanged_group_keys: string[]
}

/** An ignore rule applied to a text snapshot: from the build's visualci.yml, the test, or the project's settings. */
export type AppliedIgnoreRule = IgnoreRules & { source: 'file' | 'test' | 'project'; snapshots: string | null }

/** A review on a build: who made it, and the OAuth app and agent it came through (empty in the web app). */
export type BuildReview = {
  action: 'approve' | 'reject' | 'variant' | 'ignore'
  snapshots: number
  /** Who, as people read it: "Claude Code for Ada Lovelace", "Ada Lovelace" (the web app), "a project token (CI)". */
  by: string
  source: 'web' | 'oauth' | 'personal_token' | 'project_token'
  /** The reviewer's note: why. */
  note: string | null
  user: { name: string; login: string | null } | null
  client: string | null
  agent: string | null
  created_at: string
}

export type BuildData = {
  build: BuildDetail
  snapshots: SnapshotRow[]
  reviews?: BuildReview[]
  /** False for read-only members and visitors to a public project (the demo). */
  can_review?: boolean
  /** Why this member can't review here though they can comment: the project's approver lists. */
  review_refused?: string | null
  /** When this read began, for the next read's `since`: only the snapshots that changed since (sc-10101). */
  read_at?: string
  /** A read with `since`: `snapshots` holds only the changed ones, and `count` is how many the build has. */
  partial?: boolean
  count?: number
}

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
  /** Areas an ignore rule's `region`, `rects` or `pdf_text_patterns` left out of the diff (canvas pixels); `masked_labels`: each one's pattern. */
  masked: Region[]; masked_labels?: string[]
  /** Pixels inside the masked areas that differ: changes the mask hid. */
  masked_pixels: number
  /** Blocks of the new image that match the baseline `dy` px higher (`dy` > 0: moved down), compared where they came from: not in `regions` or the counts. */
  moved?: Moved[]
  /** Solid areas whose colour changed a little everywhere, each pixel under the threshold: counted as changed. */
  faint?: Region[]
}

/** A block that moved `dy` px (down when positive). `fraction`: eighths of a pixel more, for a block that moved by a
 * fraction of a pixel (a PDF's text moved by points), which is compared by the ink it holds. */
export type Moved = { x: number; y: number; width: number; height: number; dy: number; fraction?: number }

export type PageOp = 'unchanged' | 'changed' | 'inserted' | 'removed'
/** `masked`: the images differ only inside masked areas, so the page counts as unchanged. */
export type PageState = 'unchanged' | 'changed' | 'ignored' | 'variant' | 'within_threshold' | 'masked' | 'within_tolerance' | 'not_compared'

/** A line of a text diff, with its 1-based line numbers in the base and head (an added line has no base line). */
export type TextLine = { tag: '+' | '-' | ' '; text: string; base_line?: number; head_line?: number }

/** One JSON difference by path: `items[3].price: 10 → 12`. */
export type PathChange = { path: string; op: 'changed' | 'added' | 'removed'; before?: string; after?: string }

export type TextDetail = {
  format: TextFormat
  base_lines: number
  head_lines: number
  json_changes: PathChange[]
  json_changes_truncated: boolean
  note: string | null
  /** Each side's whole normalized text, to show either version as it was. Null for a side the snapshot doesn't have. */
  base: string | null
  head: string | null
}

export type PageRow = {
  position: number
  op: PageOp
  state: PageState
  head_index: number | null
  base_index: number | null
  head_url: string | null
  base_url: string | null
  overlay_url: string | null
  /** Retention deleted this page's images; the diff numbers remain. */
  expired: boolean
  /** Each side's image size, [width, height], when known. They differ when the page or screenshot was resized. */
  base_size?: [number, number] | null
  head_size?: [number, number] | null
  diff: DiffResult | null
  text_diff: TextLine[]
  max_changed?: string // a page within tolerance: the limit it was within
  max_changed_default?: boolean // that limit is the few pixels a screenshot gets when nothing sets a tolerance
  /** An ignored page: the ignored change it matched, with the id that removes it. */
  ignored_by?: import('./pageExceptions').IgnoredBy
}

export type SnapshotData = {
  /** False for read-only members and visitors to a public project (the demo). */
  can_review?: boolean
  /** Why this member can't review here though they can comment: the project's approver lists. */
  review_refused?: string | null
  /** Comment threads on this snapshot of the build's branch, resolved ones too. */
  threads?: Thread[]
  build_number?: number
  /** The newest earlier build of this snapshot on the branch, for "Compared with: Previous build". */
  previous?: { build: number; snapshot: string } | null
  /** What the old side is: the baseline (what review uses), or the previous build's new image (a view). */
  against?: 'baseline' | 'previous'
  snapshot: {
    id: string
    name: string
    platform: string
    kind: SnapshotKind
    format: TextFormat | null
    state: SnapshotState
    review: SnapshotReview
      error: string | null
    /** Documents drawn, but not quite as the PDF is written (form fields with a fallback appearance): one a line. */
    warning?: string
    /** A changed encrypted PDF compared by its structure: what changed from the base, one line each (sc-10569). */
    structure_changes?: string[]
    meta: Record<string, unknown>
    /** A derived picture's rectangles (visualci.yml `derived`), each with the source it draws. */
    derived_rects?: DerivedRect[] | null
    /** Text snapshots: the ignore rules applied to both sides, and where each came from. */
    ignore_rules?: AppliedIgnoreRule[] | null
    /** The build page's hints: see SnapshotRow. */
    unstable?: 'runs' | 'rerun' | 'capture' | null
    unstable_fix?: string | null
    flaky?: boolean
    same_as_build?: number
    flip_of_build?: number
  }
  pages: PageRow[]
  moved_lines: MovedLine[]
  /** Text, JSON and HTML snapshots only. */
  text: TextDetail | null
}

/** Where a derived picture draws one of its sources, in its image's pixels. */
export type DerivedRect = { x: number; y: number; width: number; height: number; source: string }

export type PlansData = {
  plans: Plan[]
  credit_pack: CreditPack
  max_auto_reload_packs: number
  stripe_enabled: boolean
}

export type PublicGallery = {
  enabled: boolean
  manifest_url: string | null
  items: { group: string; name: string; platform: string; url: string }[]
  /** PDFs from groups with `pdfs: true`: the PDF's URL and how many page images it has. */
  documents: { group: string; name: string; platform: string; url: string; pages: number }[]
  /** Versions reported with `visualci release`, newest first: each kept as it was, with its own manifest. */
  versions: { key: string; label: string; commit: string; released_at: string; manifest: string }[]
}
