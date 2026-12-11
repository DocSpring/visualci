// The docs sidebar, in order. Each slug is a Markdown file in content/docs (`index` is content/docs/index.md, served at
// /docs/). llms.txt lists the pages in the same order. scripts/prerender.mjs fails the build when a slug has no file.
export type DocsSection = { title: string; slugs: string[] }

export const docsSections: DocsSection[] = [
  { title: 'Getting started', slugs: ['index', 'quick-start', 'agents', 'skills'] },
  {
    title: 'CI providers',
    slugs: [
      'ci',
      'ci/github-actions',
      'ci/circleci',
      'ci/buildkite',
      'ci/gitlab',
      'ci/codeberg',
      'ci/jenkins',
      'ci/bitbucket',
      'ci/semaphore',
      'ci/teamcity',
      'ci/travis',
      'ci/other',
    ],
  },
  {
    title: 'Snapshot tests',
    slugs: ['snapshots/jest', 'snapshots/vitest', 'snapshots/insta', 'snapshots/syrupy', 'snapshots/rspec-snapshot', 'snapshots/laravel-rust', 'snapshots/committed'],
  },
  {
    title: 'Visual tests',
    slugs: ['screenshots', 'screenshots/playwright', 'screenshots/cypress', 'screenshots/storybook', 'screenshots/rspec', 'screenshots/mobile', 'screenshots/deterministic', 'screenshots/lost-pixel', 'pdfs', 'local-runs'],
  },
  { title: 'Local VisualCI', slugs: ['local', 'local/review', 'local/fetch', 'local/github-actions', 'local/report', 'local/agents'] },
  {
    title: 'Public gallery',
    slugs: ['gallery', 'gallery/js', 'gallery/astro', 'gallery/react', 'gallery/docusaurus', 'gallery/vitepress', 'gallery/mkdocs', 'gallery/hugo', 'gallery/ruby', 'gallery/python', 'gallery/rust', 'gallery/screenshot', 'gallery/options', 'gallery/without-ci', 'gallery/versions', 'badges'],
  },
  { title: 'Reference', slugs: ['reference/cli', 'reference/config', 'reference/api', 'reference/access', 'reference/webhooks', 'reference/review-reminders', 'reference/credits', 'self-hosting', 'self-hosting/environment-variables', 'support'] },
]

/** A page's URL: /docs/ for the index, /docs/<slug>/ for the rest. */
export const docsPath = (slug: string) => (slug === 'index' ? '/docs/' : `/docs/${slug}/`)

/** A page's Markdown copy: /docs/index.md for the index, /docs/<slug>.md for the rest. */
export const docsMarkdownPath = (slug: string) => `/docs/${slug}.md`
