import { createElement, useEffect, useState, type ComponentType } from 'react'

// Modules that have loaded, by the `import()` that loads them, so a component or page drawn after that has them at once
const loaded = new WeakMap<Promise<unknown>, unknown>()

/**
 * A module kept out of the page's first script (scripts/js-budget.mjs), once it has loaded: at once when it already
 * has, else undefined until then. For a page that holds its draw for it (OrgPage, for a newcomer's setup checklist).
 */
export function useLoaded<M>(loading: Promise<M>): M | undefined {
  const [m, setM] = useState(() => loaded.get(loading) as M | undefined)
  useEffect(() => {
    if (!m) void loading.then((x) => setM(() => x))
  }, [m, loading])
  return m
}

/**
 * A component kept out of the page's first script whose module is already loading: the caller starts the `import()`
 * when its own module is evaluated, long before the component is drawn, so it draws with the page rather than after a
 * React.lazy fallback. Until it has loaded (a page opened straight onto it), nothing.
 */
export function eager<M, P extends object>(loading: Promise<M>, pick: (m: M) => ComponentType<P>): ComponentType<P> {
  void loading.then((m) => loaded.set(loading, m))
  return function Eager(props: P) {
    const m = useLoaded(loading)
    return m ? createElement(pick(m), props) : null
  }
}
