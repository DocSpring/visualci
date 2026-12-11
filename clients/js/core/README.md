# @visualci-com/core

The snapshot queue that [VisualCI](https://visualci.com)'s test packages share. Use one of them instead:

- [`@visualci-com/playwright`](https://visualci.com/docs/screenshots/playwright/)
- [`@visualci-com/cypress`](https://visualci.com/docs/screenshots/cypress/)
- [`@visualci-com/storybook`](https://visualci.com/docs/screenshots/storybook/)

Tests queue each screenshot as a file in `visualci-snapshots/` (or `VISUALCI_SNAPSHOTS_DIR`) and a line in its
`manifest.jsonl`. When the run ends, the `visualci` CLI uploads them (`visualci upload --manifest`) and finalizes the
build: `VISUALCI_BUILD_ID` when CI created one, otherwise a local build. Nothing is uploaded without `VISUALCI_TOKEN`.
