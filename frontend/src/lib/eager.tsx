import { createElement, useEffect, useState, type ComponentType } from 'react'

/** A module kept out of the page's first script (scripts/js-budget.mjs): loads it once, and says whether it has. */
export type Loader<M> = (() => Promise<M>) & { loaded: () => M | undefined }

/**
 * A loader for `load` (an `import()`), started now when `now`: from when the caller's own module is evaluated, long
 * before anything is drawn, so a component draws with the page rather than after a React.lazy fallback. Otherwise it
 * starts when something first needs it.
 */
export function soon<M>(load: () => Promise<M>, now = true): Loader<M> {
  let loading: Promise<M> | undefined
  let module: M | undefined
  const get = () =>
    (loading ??= load().then((m) => {
      module = m
      return m
    }))
  if (now) void get()
  return Object.assign(get, { loaded: () => module })
}

/** The module once it has loaded (at once when it already has), loading it while `wanted`; undefined until then. */
export function useLoaded<M>(loader: Loader<M>, wanted = true): M | undefined {
  const [m, setM] = useState(loader.loaded)
  useEffect(() => {
    if (wanted && !m) void loader().then((x) => setM(() => x))
  }, [wanted, m, loader])
  return m
}

/** A component from such a module: nothing until the module has loaded (a page opened straight onto it), then it. */
export function eager<M, P extends object>(loader: Loader<M>, pick: (m: M) => ComponentType<P>): ComponentType<P> {
  return function Eager(props: P) {
    const m = useLoaded(loader)
    return m ? createElement(pick(m), props) : null
  }
}
