import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'

export type ThemePref = 'system' | 'light' | 'dark'
const KEY = 'vci-theme'

// The choice made on this page, which outlasts blocked storage until the page is left.
let chosen: ThemePref | null = null

function read(): ThemePref {
  if (chosen) return chosen
  try {
    const v = localStorage.getItem(KEY)
    return v === 'light' || v === 'dark' ? v : 'system'
  } catch {
    return 'system'
  }
}

const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The theme preference. The prerendered landing page renders `system` on the server, and React swaps in the stored
 * preference after hydrating (useSyncExternalStore's server snapshot), so the two renders match. The page's colours
 * come from the inline script in the HTML, which sets `data-theme` before anything paints. */
export function useTheme(): [ThemePref, (t: ThemePref) => void] {
  const pref = useSyncExternalStore(subscribe, read, () => 'system' as const)
  const set = useCallback((t: ThemePref) => {
    chosen = t
    const root = document.documentElement
    if (t === 'system') delete root.dataset.theme
    else root.dataset.theme = t
    try {
      if (t === 'system') localStorage.removeItem(KEY)
      else localStorage.setItem(KEY, t)
    } catch {
      // Storage blocked: the choice lasts for this page only.
    }
    for (const l of listeners) l()
  }, [])
  return [pref, set]
}

export function usePersistentState<T extends string>(key: string, initial: T, allowed: readonly T[]) {
  const [value, setValue] = useState<T>(() => {
    try {
      const v = localStorage.getItem(key) as T | null
      return v && allowed.includes(v) ? v : initial
    } catch {
      return initial
    }
  })
  useEffect(() => {
    try {
      localStorage.setItem(key, value)
    } catch {
      // ignore
    }
  }, [key, value])
  return [value, setValue] as const
}
