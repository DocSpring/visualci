// Prints every snapshot name capture.mjs's screenshots get under `screenshots/`, one a line, without taking any, for
// `visualci config check --names -` to check against visualci.yml's gallery: a new state folder the gallery publishes
// with no title in gallery.entries fails `mise run ci:quick` (scripts/ci/gallery_titles.sh), not the hosted build.
//
//   node gallery-names.mjs
import { snapshotNames } from './pages.mjs'

process.stdout.write(`${snapshotNames().join('\n')}\n`)
