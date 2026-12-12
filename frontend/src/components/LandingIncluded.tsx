import type { ReactNode } from 'react'

import { siteUrl } from '../lib/hosts'

/** What VisualCI already does that the sections above don't show, each linked to its docs (sc-12361). Every item is a
 * feature that works today: check its docs page before adding one. */
const ITEMS: { title: string; text: ReactNode; href: string }[] = [
  {
    title: 'GitLab, self-managed too',
    text: 'Link projects on gitlab.com or on a GitLab you run yourself.',
    href: '/docs/ci/gitlab/#your-own-gitlab',
  },
  {
    title: 'Pull requests from forks',
    text: "A second workflow sends the snapshots. The fork's code never sees your token.",
    href: '/docs/ci/github-actions/#pull-requests-from-forks',
  },
  {
    title: 'Comments pinned to pixels',
    text: 'Start a thread on a spot in an image. Agents read and answer it over MCP.',
    href: '/docs/agents/#comment-threads',
  },
  {
    title: 'Flaky screenshots',
    text: (
      <>
        Changes that flip between runs are marked. <code>visualci stability</code> runs your tests several times to find
        them.
      </>
    ),
    href: '/docs/screenshots/deterministic/#find-whats-flaky',
  },
  {
    title: 'Faint changes and moved blocks',
    text: 'A colour shift under the threshold still counts as a change. Content pushed down the page shows as moved.',
    href: '/docs/screenshots/#thresholds',
  },
  {
    title: 'Tolerances',
    text: 'Set a threshold or a changed-pixel budget for each snapshot glob in visualci.yml.',
    href: '/docs/reference/config/#tolerance',
  },
  {
    title: 'Webhooks',
    text: 'Each project can post signed events to your URL when a build waits for review or concludes.',
    href: '/docs/reference/webhooks/',
  },
  {
    title: 'CircleCI orb and GitHub Action',
    text: 'Both are published, and the action is on the GitHub Marketplace.',
    href: '/docs/ci/circleci/#orb',
  },
  {
    title: 'Compare two PDFs',
    text: 'A free tool that compares two PDFs in your browser. Both files stay on your computer.',
    href: '/tools/compare-pdfs/',
  },
]

/** The homepage's "Also included" list. */
export function LandingIncluded() {
  return (
    <section className="lp-section" id="included">
      <div className="lp-wrap">
        <h2>Also included</h2>
        <div className="lp-features">
          {ITEMS.map((item) => (
            <div key={item.title} className="lp-feature">
              <h3>
                <a href={siteUrl(item.href)}>{item.title}</a>
              </h3>
              <p>{item.text}</p>
            </div>
          ))}
        </div>
      </div>
    </section>
  )
}
