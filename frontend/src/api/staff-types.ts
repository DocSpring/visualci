// The staff pages' types: sign-ups, the waitlist and agents' feedback.

export type Signup = { name: string; email: string; login: string | null; created_at: string; heard_about: string | null }

/** Someone who signed in while sign-ups were closed, and whether they have an account now (staff). */
export type WaitlistEntry = {
  login: string
  name: string | null
  email: string | null
  /** `web`, or `mcp: <client name>`. */
  source: string
  created_at: string
  signed_up: boolean
  signed_up_at: string | null
}

/** The waitlist for the staff page: everyone on it, how many have signed up since, and the latest entries. */
export type Waitlist = { total: number; signed_up_since: number; entries: WaitlistEntry[] }

/** One piece of feedback an agent sent about VisualCI (support_send or the API), for staff. */
export type StaffFeedback = {
  id: number
  title: string
  kind: string
  description: string
  impact: string | null
  task: string | null
  tool: string | null
  error: string | null
  suggestion: string | null
  session: string | null
  channel: string
  client: string | null
  request_ids: string[] | null
  agent: unknown
  user: { email: string; name: string | null } | null
  project: string | null
  created_at: string
  notified_at: string | null
}
