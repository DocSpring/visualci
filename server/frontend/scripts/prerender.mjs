// Puts the landing page's server-rendered HTML into dist/landing.html, after `vite build` (the browser bundles) and
// `vite build --ssr` (the renderer, in dist-ssr). Fails if the placeholder is missing, so a broken build never ships a
// blank landing page.
import { readFile, rm, writeFile } from 'node:fs/promises'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const { render } = await import(pathToFileURL(`${root}dist-ssr/landing-server.js`).href)
const file = `${root}dist/landing.html`
const html = await readFile(file, 'utf8')
const placeholder = '<!--landing-->'
if (!html.includes(placeholder)) throw new Error(`${file} has no ${placeholder}`)
const body = render()
if (body.length < 1000) throw new Error(`the landing page rendered only ${body.length} characters`)
await writeFile(file, html.replace(placeholder, body))
await rm(`${root}dist-ssr`, { recursive: true, force: true })
console.log(`prerendered dist/landing.html (${body.length} characters of HTML)`)
