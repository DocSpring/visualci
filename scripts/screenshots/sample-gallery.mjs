// /screenshots/'s screenshot is drawn from a fixed set of stand-in screens, not this run's app screenshots: the page
// is a grid of every screen, so any pull request that changes or adds a screen would move tiles all over it, and a
// merge queue build that combines two such pull requests can never settle (each one's approval covers only its own
// tiles). With stand-ins, the page's shot changes only when the page itself does. The app's screens are checked in
// their own snapshots.
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { deflateSync } from 'node:zlib'

/** The stand-in screens, under `app/example/` so they never share a name (and a URL) with a real one. */
const SCREENS = ['dashboard', 'build', 'settings']
/** Each screen's colour, light and dark, as RGB. */
const COLOURS = {
  light: [
    [222, 232, 246],
    [226, 240, 228],
    [244, 234, 220],
  ],
  dark: [
    [36, 48, 68],
    [34, 56, 42],
    [64, 50, 36],
  ],
}
const SIZES = { 1440: [1440, 900], 390: [390, 844] }

/** The stand-ins' names, as the gallery lists shots (`app/example/build/1440-dark-2x`). */
export const SAMPLE_SHOTS = SCREENS.flatMap((screen) =>
  ['1440-light', '1440-dark', '390-light', '390-dark'].flatMap((v) => [`app/example/${screen}/${v}`, `app/example/${screen}/${v}-2x`]),
)

/** Whether a gallery image name (`screenshots/app/example/…`) is a stand-in. */
export const isSample = (name) => name.startsWith('screenshots/app/example/')

const CRC = Array.from({ length: 256 }, (_, n) => {
  let c = n
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
  return c >>> 0
})

function crc32(bytes) {
  let c = 0xffffffff
  for (const b of bytes) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function chunk(type, data) {
  const out = Buffer.alloc(12 + data.length)
  out.writeUInt32BE(data.length, 0)
  out.write(type, 4, 'latin1')
  data.copy(out, 8)
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length)
  return out
}

/** A screen-shaped PNG: `colour`, with a darker bar across the top where a page's header would be. */
function standIn(width, height, colour) {
  const bar = Math.round(height * 0.08)
  const row = (y) => {
    const shade = y < bar ? 0.82 : 1
    const line = Buffer.alloc(1 + width * 3)
    for (let x = 0; x < width; x++) colour.forEach((c, i) => (line[1 + x * 3 + i] = Math.round(c * shade)))
    return line
  }
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr.set([8, 2, 0, 0, 0], 8)
  const raw = Buffer.concat(Array.from({ length: height }, (_, y) => row(y)))
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  return Buffer.concat([signature, chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))])
}

/** Write the stand-ins under `dir` (`<dir>/app/example/build/1440-dark-2x.png`), for the gallery to be drawn from. */
export async function writeSamples(dir) {
  for (const shot of SAMPLE_SHOTS) {
    const [, , screen, variant] = shot.split('/')
    const [width, theme, two] = variant.split('-')
    const scale = two === '2x' ? 2 : 1
    const [w, h] = SIZES[width]
    const file = join(dir, `${shot}.png`)
    await mkdir(dirname(file), { recursive: true })
    await writeFile(file, standIn(w * scale, h * scale, COLOURS[theme][SCREENS.indexOf(screen)]))
  }
}

/** A stand-in for any gallery image (`screenshots/app/build/changes/1440-dark-2x.png`, or its `.thumb.webp`): a screen
 *  of that size and theme, in a colour fixed by the screen's name. For pages that show the gallery where this run has
 *  no screenshots of their own to serve (the journeys), so each figure is a picture rather than its alt text. */
export function standInFor(name) {
  const parts = name.replace(/\.(png|thumb\.webp)$/, '').split('/')
  const [width, theme, two] = (parts.pop() ?? '').split('-')
  const [w, h] = SIZES[width] ?? SIZES[1440]
  const scale = two === '2x' ? 2 : 1
  const shade = theme === 'dark' ? 'dark' : 'light'
  const index = [...parts.join('/')].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 9973, 0) % SCREENS.length
  return standIn(w * scale, h * scale, COLOURS[shade][index])
}
