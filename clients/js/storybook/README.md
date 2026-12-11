# @visualci-com/storybook

Screenshot every story of a Storybook for [VisualCI](https://visualci.com). It reads the stories from the build's
`index.json`, opens each one alone in Chromium at every viewport you list, waits for its play function, pins `Date`
and `Math.random`, and uploads the screenshots with the `visualci` CLI. A story that throws or hangs is sent as failed; the command
exits 0 unless you pass `--fail-on-error`.

```sh
npm install --save-dev @visualci-com/storybook playwright
npx playwright install chromium
npx storybook build
npx visualci-storybook storybook-static --viewports 1280x800,375x812
```

Leave a story out with `tags: ['visualci-skip']`, or pick stories by id with `--include` and `--exclude`. Nothing is
uploaded without `VISUALCI_TOKEN`: the screenshots stay in `visualci-snapshots/`. The full guide is at
https://visualci.com/docs/screenshots/storybook/.
