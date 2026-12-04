import type { PickerSearch, RepositoryPicker } from '../api/types'

/**
 * What the picker's list leaves out, under its search box: an account whose repositories the last GitHub sign-in
 * listed only in part ("Showing the first 1,000 of 4,210 on acme; search finds the rest"), and why a search didn't
 * reach GitHub (rate limited, the sign-in's token expired, GitHub not answering).
 */
export function PickerNotes({ picker, installation, signIn }: { picker: Pick<RepositoryPicker, 'installations' | 'query' | 'search'>; installation?: string; signIn: string }) {
  const partial = picker.installations.filter(
    (i) => (!installation || i.installation_id === installation) && i.total != null && i.listed < i.total,
  )
  const searched = picker.query.trim().length >= 2 ? searchNote(picker.search, signIn) : null
  if (partial.length === 0 && !searched) return null
  return (
    <div className="picker-notes">
      {partial.map((i) => (
        <p key={i.installation_id} className="muted">
          Showing the first {count(i.listed)} of {count(i.total ?? 0)} on <b>{i.account_login}</b>; search finds the rest.
        </p>
      ))}
      {searched}
    </div>
  )
}

function searchNote(search: PickerSearch, signIn: string) {
  switch (search) {
    case 'rate_limited':
      return (
        <p className="muted" role="status">
          Too many searches, try again in a minute. This lists only what your last sign-in found.
        </p>
      )
    case 'sign_in_again':
      return (
        <p className="muted picker-note-action" role="status">
          <span>Searching GitHub needs a fresh sign-in.</span>
          <a className="btn btn-sm" href={signIn}>
            Sign in with GitHub again to search
          </a>
        </p>
      )
    case 'unavailable':
      return (
        <p className="muted" role="status">
          GitHub’s search didn’t answer, so this lists only what your last sign-in found. Try again in a moment.
        </p>
      )
    default:
      return null
  }
}

const count = (n: number) => n.toLocaleString('en-US')
