// Phosphor's icons carry six weights each (thin, light, regular, bold, fill, duotone), and every icon the app imports
// brings all six: 78 KB of the app's script. The app draws three, so the build keeps those. icon-weights.test.ts fails
// when the code asks for another one.

/** The weights the app draws: regular (the default), and `weight="bold"` or `"fill"`. */
export const ICON_WEIGHTS = ['regular', 'bold', 'fill']

const DEFS = /@phosphor-icons[\\/]react[\\/]dist[\\/]defs[\\/][^\\/]+\.es\.js$/

/** One icon's definitions with only `keep`'s weights. Each weight is an entry of its own, `  [\n    "name",` to `  ]`;
 * a file laid out otherwise (a new Phosphor release) fails the build rather than lose an icon. */
export function keepWeights(code, keep = ICON_WEIGHTS) {
  const entries = [...code.matchAll(/^ {2}\[\n {4}"([a-z]+)",\n[\s\S]*?^ {2}\],?\n/gm)]
  if (entries.length !== 6) throw new Error(`icon-weights: expected six weights, found ${entries.length}`)
  const kept = entries.filter((e) => keep.includes(e[1])).map((e) => e[0].replace(/\],?\n$/, '],\n'))
  const start = entries[0].index
  const last = entries[entries.length - 1]
  return code.slice(0, start) + kept.join('').replace(/,\n$/, '\n') + code.slice(last.index + last[0].length)
}

/** The Vite plugin: Phosphor's definitions files, cut to the app's weights. */
export function iconWeights() {
  return {
    name: 'icon-weights',
    transform(code, id) {
      return DEFS.test(id) ? { code: keepWeights(code), map: null } : null
    },
  }
}
