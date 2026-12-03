import { parseSearchWith, stringifySearchWith } from '@tanstack/react-router'

/**
 * The app's addresses keep plain values plain: `?installation=5002&page=2`, not the router's default
 * `?installation=%225002%22`, which JSON-quotes a string that looks like a number so it reads back as a string.
 * A plain value reads back as the router's decoder makes it (`5002` a number, `true` a flag, the rest strings), so each
 * route's `validateSearch` converts what it needs, such as `String(search.installation)`. Only objects and arrays go
 * through JSON.
 */
function parseStructured(value: string): unknown {
  const parsed: unknown = JSON.parse(value)
  if (typeof parsed !== 'object' || parsed === null) throw new Error('a plain value stays a string')
  return parsed
}

export const parseSearch = parseSearchWith(parseStructured)
export const stringifySearch = stringifySearchWith(JSON.stringify, parseStructured)
