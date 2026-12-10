import { siteUrl } from '../lib/hosts'
import {
  siAndroid,
  siApple,
  siBitbucket,
  siBitrise,
  siBuildkite,
  siCircleci,
  siClaude,
  siCursor,
  siCypress,
  siFlutter,
  siGithubactions,
  siGitlab,
  siGooglegemini,
  siJenkins,
  siJest,
  siPytest,
  siReact,
  siRuby,
  siRust,
  siSemaphoreci,
  siTeamcity,
  siTravisci,
  siVitest,
} from 'simple-icons'
import { blacksmith, depot, openai, playwright, vscode, type Mark } from './integration-marks'
import './integrations.css'

// The landing page's integrations: what VisualCI works with today, in three rows (the tests that make the files, the
// CI that sends them, the coding agents that review them), each logo linked to its setup guide. Only what has a guide
// and works now goes here (Nathan, 11 Dec 2026, after Percy's row of SDKs). Most logos come from Simple Icons; the rest
// are in integration-marks.ts.
type Logo = Mark & { name: string; guide: string }

const simple = (name: string, icon: { path: string }, guide: string): Logo => ({ name, viewBox: '0 0 24 24', path: icon.path, guide })
const own = (name: string, mark: Mark, guide: string): Logo => ({ name, ...mark, guide })

const RUNNERS = '/docs/ci/github-actions/#blacksmith-depot-and-other-runners'
const MOBILE = '/docs/screenshots/mobile/'

export const frameworkLogos: Logo[] = [
  own('Playwright', playwright, '/docs/screenshots/playwright/'),
  simple('Cypress', siCypress, '/docs/screenshots/cypress/'),
  simple('RSpec', siRuby, '/docs/screenshots/rspec/'),
  simple('Jest', siJest, '/docs/snapshots/jest/'),
  simple('Vitest', siVitest, '/docs/snapshots/vitest/'),
  simple('pytest', siPytest, '/docs/snapshots/syrupy/'),
  simple('insta', siRust, '/docs/snapshots/insta/'),
  simple('iOS', siApple, `${MOBILE}#ios`),
  simple('Android', siAndroid, `${MOBILE}#android`),
  simple('React Native', siReact, `${MOBILE}#react-native-detox`),
  simple('Flutter', siFlutter, `${MOBILE}#flutter-golden-tests`),
]

export const ciLogos: Logo[] = [
  simple('GitHub Actions', siGithubactions, '/docs/ci/github-actions/'),
  simple('CircleCI', siCircleci, '/docs/ci/circleci/'),
  simple('Buildkite', siBuildkite, '/docs/ci/buildkite/'),
  own('Blacksmith', blacksmith, RUNNERS),
  own('Depot', depot, RUNNERS),
  simple('GitLab CI', siGitlab, '/docs/ci/gitlab/'),
  simple('Jenkins', siJenkins, '/docs/ci/jenkins/'),
  simple('Bitbucket', siBitbucket, '/docs/ci/bitbucket/'),
  simple('Semaphore', siSemaphoreci, '/docs/ci/semaphore/'),
  simple('TeamCity', siTeamcity, '/docs/ci/teamcity/'),
  simple('Bitrise', siBitrise, '/docs/ci/other/'),
  simple('Travis CI', siTravisci, '/docs/ci/travis/'),
]

export const agentLogos: Logo[] = [
  simple('Claude Code', siClaude, '/docs/agents/#connect'),
  own('Codex', openai, '/docs/agents/#connect'),
  simple('Cursor', siCursor, '/docs/skills/#the-plugin'),
  simple('Gemini CLI', siGooglegemini, '/docs/skills/#the-plugin'),
  own('VS Code', vscode, '/docs/agents/#connect'),
]

const ROWS: { id: string; title: string; logos: Logo[] }[] = [
  { id: 'tests', title: 'Test frameworks', logos: frameworkLogos },
  { id: 'ci', title: 'CI providers', logos: ciLogos },
  { id: 'agents', title: 'Coding agents', logos: agentLogos },
]

export function Integrations() {
  return (
    <section className="lp-ci lp-integrations" aria-label="Works with">
      {ROWS.map((row) => (
        <div key={row.id} className="lp-wrap lp-ci-inner">
          <p className="lp-ci-title" id={`lp-int-${row.id}`}>
            {row.title}
          </p>
          <ul className="lp-ci-logos" aria-labelledby={`lp-int-${row.id}`}>
            {row.logos.map((logo) => (
              <li key={logo.name}>
                <a href={siteUrl(logo.guide)} aria-label={`${logo.name} setup guide`}>
                  <svg viewBox={logo.viewBox} aria-hidden="true" focusable="false">
                    <path d={logo.path} fill="currentColor" />
                  </svg>
                  <span>{logo.name}</span>
                </a>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </section>
  )
}
