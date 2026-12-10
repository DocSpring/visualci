#!/usr/bin/env bash
# Every screenshot state VisualCI's own gallery publishes has a title in visualci.yml's gallery.entries: with
# gallery.strict on, the hosted build fails without one (gallery_untitled), a whole CI round later (builds 5189 and 5209,
# 10 Dec 2026). The names come from scripts/screenshots/pages.mjs, no browser needed, and the rule is the server's
# (`visualci config check --names`). Runs where the CLI is built: on the build machine (scripts/ci/build_machine.sh), or
# with VISUALCI_CLI naming a built binary (visual.sh, before it captures).
#
#   scripts/ci/gallery_titles.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
names=$(node scripts/screenshots/gallery-names.mjs)
if [ -n "${VISUALCI_CLI-}" ]; then
  printf '%s\n' "$names" | "$VISUALCI_CLI" config check visualci.yml --names - >/dev/null
else
  printf '%s\n' "$names" | cargo run -q --locked -p visualci-cli -- config check visualci.yml --names - >/dev/null
fi
