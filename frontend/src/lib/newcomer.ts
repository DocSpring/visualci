/**
 * Whether this browser has seen one of the user's organizations with a project, or a project with a build. Without it,
 * index.html preloads the setup checklist's chunk beside the app's script (setup-preload.ts), so a newcomer's first
 * screen draws as soon as the rest of the page; with it, nobody else downloads that chunk.
 */
export const SET_UP_KEY = 'vci-set-up'

export function markSetUp() {
  try {
    if (!localStorage.getItem(SET_UP_KEY)) localStorage.setItem(SET_UP_KEY, '1')
  } catch {
    // Storage off (a private window): the chunk keeps preloading, as for a newcomer
  }
}

/** Whether this browser has seen it: then nothing loads the setup checklist until a page shows it. */
export function isSetUp(): boolean {
  try {
    return localStorage.getItem(SET_UP_KEY) != null
  } catch {
    return false
  }
}

/**
 * Whether a newcomer's first screen offers "Already use VisualCI with another sign-in?": a new account made by one
 * forge sign-in, with one organization and no project in it. Someone who uses GitHub at work and GitLab at home, with
 * different emails, gets a second, empty account; the hint says how to link instead. It reads only this account, so
 * it says nothing about whether another one exists. Gone once there's a project or a second sign-in.
 */
export function offersLinkHint(identities: number, organizations: number, projects: number): boolean {
  return identities === 1 && organizations === 1 && projects === 0
}
