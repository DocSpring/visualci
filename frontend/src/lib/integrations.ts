// What VisualCI works with today, for the landing page's integrations (Integrations.tsx): the tests that make the
// files, the CI that sends them, the coding agents that review them, each linked to its setup guide. Only what has a
// guide and works now goes here (Nathan, 11 Dec 2026, after Percy's row of SDKs). The logos are symbols in
// public/integrations.svg, named by `icon`, so their paths never reach the page's script; the sprite test rebuilds that
// file from Simple Icons and integration-marks.ts and fails when it's out of date.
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
  si('Jenkins', 'jenkins', '/docs/ci/jenkins/'),
  si('Bitbucket', 'bitbucket', '/docs/ci/bitbucket/'),
  si('Semaphore', 'semaphoreci', '/docs/ci/semaphore/'),
  si('TeamCity', 'teamcity', '/docs/ci/teamcity/'),
  si('Bitrise', 'bitrise', '/docs/ci/other/'),
  si('Travis CI', 'travisci', '/docs/ci/travis/'),
]

const agentLogos: Logo[] = [
  si('Claude Code', 'claude', '/docs/agents/#connect'),
  own('Codex', 'openai', '0 0 16 16', '/docs/agents/#connect'),
  si('Cursor', 'cursor', '/docs/skills/#the-plugin'),
  si('Gemini CLI', 'googlegemini', '/docs/skills/#the-plugin'),
  own('VS Code', 'vscode', '0 0 24 24', '/docs/agents/#connect'),
]

export const integrationRows: { id: string; title: string; logos: Logo[] }[] = [
  { id: 'tests', title: 'Test frameworks', logos: frameworkLogos },
  { id: 'ci', title: 'CI providers', logos: ciLogos },
  { id: 'agents', title: 'Coding agents', logos: agentLogos },
]
