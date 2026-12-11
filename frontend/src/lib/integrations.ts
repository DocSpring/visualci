// What VisualCI works with today, for the landing page's integrations (Integrations.tsx): the tests that make the
// files and the CI that sends them, each linked to its setup guide. Only what has a guide and works now goes here
// (Nathan, 11 Dec 2026, after Percy's row of SDKs), and no coding agents (Nathan, 11 Dec 2026). The logos are symbols
// in public/integrations.svg, named by `icon`, so their paths never reach the page's script; the sprite test fails
// when that file is out of date (`node scripts/integrations-sprite.mjs` rebuilds it).
export type Logo = { name: string; icon: string; viewBox: string; guide: string }

/** A Simple Icons logo, by its slug. */
const si = (name: string, icon: string, guide: string): Logo => ({ name, icon, viewBox: '0 0 24 24', guide })
/** A logo from integration-marks.ts, with its own shape. */
const own = (name: string, icon: string, viewBox: string, guide: string): Logo => ({ name, icon, viewBox, guide })

const RUNNERS = '/docs/ci/github-actions/#blacksmith-depot-and-other-runners'
const MOBILE = '/docs/screenshots/mobile/'

const frameworkLogos: Logo[] = [
  own('Playwright', 'playwright', '0 0 128 128', '/docs/screenshots/playwright/'),
  si('Cypress', 'cypress', '/docs/screenshots/cypress/'),
  si('Storybook', 'storybook', '/docs/screenshots/storybook/'),
  si('RSpec', 'ruby', '/docs/screenshots/rspec/'),
  si('Jest', 'jest', '/docs/snapshots/jest/'),
  si('Vitest', 'vitest', '/docs/snapshots/vitest/'),
  si('pytest', 'pytest', '/docs/snapshots/syrupy/'),
  si('insta', 'rust', '/docs/snapshots/insta/'),
  si('iOS', 'apple', `${MOBILE}#ios`),
  si('Android', 'android', `${MOBILE}#android`),
  si('React Native', 'react', `${MOBILE}#react-native-detox`),
  si('Flutter', 'flutter', `${MOBILE}#flutter-golden-tests`),
]

const ciLogos: Logo[] = [
  si('GitHub Actions', 'githubactions', '/docs/ci/github-actions/'),
  si('CircleCI', 'circleci', '/docs/ci/circleci/'),
  si('Buildkite', 'buildkite', '/docs/ci/buildkite/'),
  own('Blacksmith', 'blacksmith', '0 0 32 32', RUNNERS),
  own('Depot', 'depot', '0 0 512 512', RUNNERS),
  si('GitLab CI', 'gitlab', '/docs/ci/gitlab/'),
  si('Forgejo Actions', 'forgejo', '/docs/ci/codeberg/#forgejo-actions'),
  own('Woodpecker', 'woodpecker', '67.27 33.169 284.538 253.96', '/docs/ci/codeberg/#woodpecker'),
  si('Jenkins', 'jenkins', '/docs/ci/jenkins/'),
  si('Bitbucket', 'bitbucket', '/docs/ci/bitbucket/'),
  si('Semaphore', 'semaphoreci', '/docs/ci/semaphore/'),
  si('TeamCity', 'teamcity', '/docs/ci/teamcity/'),
  si('Bitrise', 'bitrise', '/docs/ci/other/'),
  si('Travis CI', 'travisci', '/docs/ci/travis/'),
]

/** `columns`: on a wide screen, the row's logos in a grid this many wide, so they fill even rows rather than leave a
 * few alone on the last (CI providers: 14, in two rows of 7). */
export const integrationRows: { id: string; title: string; logos: Logo[]; columns?: number }[] = [
  { id: 'tests', title: 'Test frameworks', logos: frameworkLogos },
  { id: 'ci', title: 'CI providers', logos: ciLogos, columns: Math.ceil(ciLogos.length / 2) },
]
