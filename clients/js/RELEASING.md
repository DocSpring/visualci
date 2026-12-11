# Releasing the JS test packages

`@visualci-com/core`, `@visualci-com/playwright`, `@visualci-com/cypress` and `@visualci-com/storybook` share one version and are
released together. `.github/workflows/release-js.yml` publishes them from a `js-v*` tag through npm trusted
publishing, with provenance and no npm token.

npm only lets a package trust a workflow once the package exists, so each package's first version is published by
hand by an owner of the `visualci-com` npm organization. Every later release goes through the workflow.

## The first publish (once, by an owner of the npm organization)

On a Mac with Node 24 (`node --version`) and pnpm 10 (`corepack enable`), from a clean checkout of the commit you
were asked to publish (a commit of #763's branch, or the commit it merged as). Set `SHA` to it; with none given, #763's
head:

```sh
git clone https://github.com/DocSpring/visualci.git ~/visualci-js-release
cd ~/visualci-js-release
SHA="${SHA:-$(gh pr view 763 --repo DocSpring/visualci --json headRefOid -q .headRefOid)}"
git checkout "$SHA"
cd clients/js
pnpm install --frozen-lockfile
pnpm --filter @visualci-com/playwright exec playwright install chromium
pnpm build && pnpm test
for p in core playwright cypress storybook; do (cd "$p" && pnpm pack --pack-destination ../packs); done
npm login
```

`pnpm pack` turns the `workspace:*` dependencies into `0.1.0`. Never `npm publish` a package folder, which would ship
`workspace:*` and break every install. Publish the four tarballs in this order: core first, since the others depend on
it, and playwright before storybook. npm asks for a one-time code on each.

```sh
npm publish ./packs/visualci-com-core-0.1.0.tgz --access public
npm publish ./packs/visualci-com-playwright-0.1.0.tgz --access public
npm publish ./packs/visualci-com-cypress-0.1.0.tgz --access public
npm publish ./packs/visualci-com-storybook-0.1.0.tgz --access public
```

Then, for each of the four packages, open its settings page and add the trusted publisher:

- https://www.npmjs.com/package/@visualci-com/core/access
- https://www.npmjs.com/package/@visualci-com/playwright/access
- https://www.npmjs.com/package/@visualci-com/cypress/access
- https://www.npmjs.com/package/@visualci-com/storybook/access

Under **Trusted Publisher**, choose **GitHub Actions** and enter:

| Field                  | Value             |
| ---------------------- | ----------------- |
| Organization or user   | `DocSpring`       |
| Repository             | `visualci`        |
| Workflow filename      | `release-js.yml`  |
| Environment            | (leave empty)     |

Under **Allowed actions**, tick **Allow npm publish**: by default npm allows only `npm stage publish`, and the
workflow runs `npm publish`. Save, then under **Publishing access** choose **Require two-factor authentication and
disallow tokens**: from now on only the workflow publishes. Delete `~/visualci-js-release` afterwards.

The web form asks for a new one-time password on every change. The CLI does the same for each package with one:

```sh
npm trust github @visualci-com/core --repo DocSpring/visualci --file release-js.yml --allow-publish
npm access set mfa=publish @visualci-com/core
```

Don't push a `js-v0.1.0` tag: 0.1.0 is already on npm, so the workflow would publish nothing. The first release
through it is 0.1.1.

## Every later release

1. In a pull request, set the same new version in all four `package.json` files (`pnpm test` checks they agree).
2. Once it's merged, tag the merge commit and push the tag:

   ```sh
   git tag js-v0.1.1 <merge commit> && git push origin js-v0.1.1
   ```

The workflow checks the tag matches every package, builds, tests and packs them in a job with no npm access, then
publishes the tarballs in order from a second job. A rerun after a partial publish skips what npm already has.
