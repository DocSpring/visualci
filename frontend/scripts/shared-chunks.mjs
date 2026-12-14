// The code the pages load at the start (the app, the landing page, the docs), in chunks named by which of those pages
// load it, whatever lazy chunks also import it. Rolldown's own split counts each lazy chunk as one more page: when the
// cigen page (loaded when opened, #887) imported a few small modules the app already loads, it cut them out into
// chunks of their own, and the app's script grew 1.4 KB in seven small chunks where it had three.
//
// A module goes in a named chunk only when the pages that load it at the start are every page that can ever load it.
// Code a page loads later through a lazy chunk (the docs' Compare PDFs tool, say) stays in Rolldown's own split, so
// that page never loads another page's chunk to get it. Each page's own entry module stays there too.

import { fileURLToPath } from 'node:url'

/** Each HTML page's script, by the page's name. */
const ENTRIES = Object.fromEntries(
  ['main', 'landing-client', 'docs-client'].map((n) => [n, fileURLToPath(new URL(`../src/${n}.tsx`, import.meta.url))]),
)

/** One icon's modules in Phosphor's package (`dist/csr/Check.es.js`, `dist/defs/Check.es.js`), with the icon's name. */
const ICON = /[\\/]@phosphor-icons[\\/]react[\\/]dist[\\/](?:csr|defs)[\\/](\w+)\.es\.js$/
/** The app's imports from Phosphor's index: `import { CheckIcon, XIcon } from '@phosphor-icons/react'`. */
const ICON_IMPORT = /import\s*\{([^}]*)\}\s*from\s*["']@phosphor-icons\/react["']/g

/** The icons a module's code imports from Phosphor's index, by name (`Check`). */
function iconsIn(code) {
  const names = []
  for (const m of (code ?? '').matchAll(ICON_IMPORT))
    for (const n of m[1].split(',')) {
      const name = /^\s*(\w+)Icon\b/.exec(n)?.[1]
      if (name) names.push(name)
    }
  return names
}

/** Every module `from` reaches through static imports, and through dynamic ones too when `lazy`. */
function reach(from, ctx, lazy) {
  const seen = new Set([from])
  const todo = [from]
  while (todo.length) {
    const info = ctx.getModuleInfo(todo.pop())
    for (const id of [...(info?.importedIds ?? []), ...(lazy ? (info?.dynamicallyImportedIds ?? []) : [])]) {
      if (!seen.has(id)) {
        seen.add(id)
        todo.push(id)
      }
    }
  }
  return seen
}

/** The code-splitting group: its `name` gives a module the pages that load it at the start (`shared-docs-landing-main`),
 * or null to leave it to Rolldown. */
export function sharedChunks() {
  let graph = null
  const entryIds = new Set(Object.values(ENTRIES))
  return {
    name: (id, ctx) => {
      // Worked out once per build, on the first module asked about: the graph is complete by then
      graph ??= Object.entries(ENTRIES).map(([page, entry]) => {
        const start = reach(entry, ctx, false)
        const ever = reach(entry, ctx, true)
        // The icons the page's modules import, so an icon goes by the pages that use it
        const icons = (mods) => new Set([...mods].flatMap((m) => iconsIn(ctx.getModuleInfo(m)?.code)))
        return { page, start, ever, startIcons: icons(start), everIcons: icons(ever) }
      })
      if (entryIds.has(id)) return null
      // The app imports each icon by name from Phosphor's index, so in the graph every page that imports the index
      // reaches every icon. An icon goes instead by the pages whose modules name it.
      const icon = ICON.exec(id)?.[1]
      const start = graph.filter((g) => (icon ? g.startIcons.has(icon) : g.start.has(id)))
      const ever = graph.filter((g) => (icon ? g.everIcons.has(icon) : g.ever.has(id)))
      if (!start.length || ever.length !== start.length) return null
      return `shared-${start.map((g) => g.page).sort().join('-')}`
    },
    tags: ['$initial'],
    // A module's imports go by their own pages, not into the chunk of the first module that imports them
    includeDependenciesRecursively: false,
  }
}
