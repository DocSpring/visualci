// A project's settings as the server sends them (`project_settings::Settings`), its webhook, and what a change sends.
import type { ApproversMode, CiMode, Renderer, ScopedIgnoreRule } from './types'

export type ProjectSettings = {
  slug: string
  name: string
  /** The forge (`github`) and the repository's URL. */
  forge: string | null
  repository_url: string | null
  /** The forge's VisualCI app is installed on it: checks on pull requests, and access follows repository permission. */
  forge_app_installed: boolean
  /** The GitLab project it was added for, while VisualCI's bot waits to be invited (left out otherwise). */
  gitlab_pending_url?: string
  /** The username of VisualCI's GitLab bot to invite, while it's waited for (left out otherwise). */
  gitlab_bot?: string
  /** Why a sync unlinked it, with the fix, until it's linked again (left out otherwise; members only). */
  link_lost?: string
  /** The link that fixes it, when it's one click away (the GitHub App's settings, a repository's collaborators). */
  link_lost_fix?: { label: string; url: string }
  /** When the project's own GitLab access token expires (`2027-12-01`); left out without one. The token is never sent. */
  forge_token_expires_on?: string
  /** When the forge's webhook last delivered a verified event, or VisualCI added it (GitLab). */
  forge_webhook_at: string | null
  /** Whether the screenshots visualci.yml's `gallery` names are public. */
  gallery_enabled: boolean
  /** Whether the project's tokens (CI's agents) may approve changes; off (the default) keeps approving with people. */
  tokens_can_approve: boolean
  approvers_mode: ApproversMode
  /** Logins of members who can't approve here (`except` mode). */
  cant_approve: string[]
  /** Logins and `@org/team`s that approve (`only` mode). */
  approvers: string[]
  /** Whether VisualCI comments on pull requests when nothing changed (off: only the check). */
  comment_when_unchanged: boolean
  /** Minutes a CI build may go without an upload before VisualCI closes it as timed out (10 to 360). */
  receive_timeout_minutes: number
  /** Where VisualCI posts the project's build events; null with none (and for anyone but its members). */
  webhook: ProjectWebhook | null
  /** Whether the people who can approve hear of a build whose changes have waited 15 minutes, by email and in Slack. */
  review_reminders: boolean
  /** The Slack incoming webhook review reminders post to; null with none (and for anyone but its members). */
  slack_webhook: SlackWebhook | null
  /** Anyone, signed in or not, can read its builds and diffs. */
  public: boolean
  /** GitHub says its repository is public (checked on linking and once a day). Only then can it be public. */
  repository_public: boolean
  /** GitHub says its repository is public with an OSI-approved licence (checked on linking and once a day). */
  open_source: boolean
  /** Why it isn't open source, or its licence when it is. */
  open_source_note: string | null
  /** Its builds use the open source pool now: open source, public, and not withdrawn. */
  open_source_pool: boolean
  open_source_withdrawn: boolean
  /** A change VisualCI made on its own (made private when its repository went private), until it's dismissed. */
  notice: string | null
  default_branch: string
  ci_mode: CiMode
  renderer: Renderer
  dpi: number
  /** `null`: the default for each snapshot's kind (0.05 for a screenshot, exact for a PDF), with `ignore_anti_aliasing`. */
  threshold: number | null
  /** How much of a page may change and still count as within tolerance (`200px`, `0.5%`); null is off. */
  max_changed: string | null
  ignore_anti_aliasing: boolean | null
  ignore_rules: ScopedIgnoreRule[]
}

/** Where VisualCI posts the project's build events, whether its secret is set (never the secret), and the last delivery. */
export type ProjectWebhook = {
  url: string
  secret_set: boolean
  events: string[]
  last_delivery: {
    event: string
    /** `pending` (waiting to be tried again), `sent`, `failed` (after five attempts) or `skipped`. */
    state: 'pending' | 'sent' | 'failed' | 'skipped'
    attempts: number
    response_status: number | null
    error: string | null
    at: string
    sent_at: string | null
  } | null
}

/** The project's Slack incoming webhook: the URL's last four characters (never the URL) and the last reminder posted. */
export type SlackWebhook = {
  url_ends_with: string
  last_delivery: ProjectWebhook['last_delivery']
}

/** What `PATCH` on a project takes: any of its settings, and the fields only a change has. */
export type ProjectChange = Partial<Omit<ProjectSettings, 'webhook' | 'slack_webhook'>> & {
  forge_token?: string
  dismiss_notice?: boolean
  move_link?: boolean
  /** Back to the default for each snapshot's kind, in place of `threshold` and `ignore_anti_aliasing`. */
  default_diff_options?: boolean
  /** An empty string removes the webhook and its secret. */
  webhook_url?: string
  webhook_secret?: string
  /** A Slack incoming webhook URL for review reminders; an empty string removes it. */
  slack_webhook_url?: string
}
