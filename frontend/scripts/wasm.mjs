// Builds crates/visualci-wasm for the browser and puts it at public/visualci-pdf.wasm, for the site's "Compare two
// PDFs" page (src/tools/compare/). The same diff, fingerprint and page alignment code the server runs, so the page
// shows what VisualCI would.
//
// Needs Rust's wasm32-unknown-unknown target (`rustup target add wasm32-unknown-unknown`). Without Rust it warns and
// leaves the page's tool unable to start, unless VISUALCI_REQUIRE_WASM=1 (the production site's build), where it fails.
// VISUALCI_SKIP_WASM=1 skips it quietly, for a build that serves no site page (the app's image).
import { spawnSync } from 'node:child_process'
import { copyFile, mkdir, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { root } from './docs-source.mjs'

const repo = join(root, '..')
const target = 'wasm32-unknown-unknown'
const out = join(root, 'public/visualci-pdf.wasm')
const required = process.env.VISUALCI_REQUIRE_WASM === '1'

// The app's image (docker/app.Dockerfile) serves no site page, so it builds without the wasm on purpose.
if (process.env.VISUALCI_SKIP_WASM === '1') {
  console.log('wasm: skipped (VISUALCI_SKIP_WASM=1: this build serves no Compare two PDFs page)')
  process.exit(0)
}

const build = spawnSync('cargo', ['build', '--release', '--locked', '-p', 'visualci-wasm', '--target', target], {
  cwd: repo,
  stdio: 'inherit',
})
if (build.error || build.status !== 0) {
  const why = build.error ? `cargo isn't available (${build.error.code})` : `cargo build failed (exit ${build.status})`
  if (required) {
    console.error(`wasm: ${why}; the Compare two PDFs page needs it`)
    process.exit(1)
  }
  console.warn(`wasm: ${why}; skipping public/visualci-pdf.wasm (the Compare two PDFs page won't run)`)
  process.exit(0)
}
await mkdir(join(root, 'public'), { recursive: true })
await copyFile(join(repo, `target/${target}/release/visualci_wasm.wasm`), out)
console.log(`wasm: public/visualci-pdf.wasm (${Math.round((await stat(out)).size / 1024)} KiB)`)
