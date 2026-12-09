import { createElement, useEffect, useState, type ComponentType } from 'react'

/**
 * A component kept out of the page's first script (scripts/js-budget.mjs) whose module is already loading: the caller
 * starts the `import()` when its own module is evaluated, long before the component is drawn, so it draws with the
 * page rather than after a React.lazy fallback. Until it has loaded (a page opened straight onto it), nothing.
 */
export function eager<M, P extends object>(loading: Promise<M>, pick: (m: M) => ComponentType<P>): ComponentType<P> {
  let loaded: ComponentType<P> | undefined
  void loading.then((m) => {
    loaded = pick(m)
  })
  return function Eager(props: P) {
    const [Component, setComponent] = useState(() => loaded)
    useEffect(() => {
      if (!Component) void loading.then((m) => setComponent(() => pick(m)))
    }, [Component])
    return Component ? createElement(Component, props) : null
  }
}
