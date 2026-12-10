import { describe, expect, it } from 'vitest'
import { Integrations } from '../components/Integrations'
import { Logo, Mark } from '../components/Logo'
import { DocsPage, type DocsPageData } from '../pages/DocsPage'
import { renderStatic } from './render'

const page: DocsPageData = {
  slug: 'quick-start',
  title: 'Quick start',
  description: 'Send your first build.',
  html: '<p>Install the CLI, then create a build.</p><pre><code>visualci build create</code></pre>',
  nav: [
    {
      title: 'Start',
      pages: [
        { slug: 'index', title: 'Overview' },
        { slug: 'quick-start', title: 'Quick start' },
      ],
    },
    { title: 'Snapshots', pages: [{ slug: 'snapshots/vitest', title: 'Vitest' }] },
  ],
}

describe('site', () => {
  it('integrations', () => {
    expect(renderStatic(<Integrations />)).toMatchSnapshot()
  })
  it('logo', () => {
    // The linked logo needs the router; the plain one is what the landing page and docs show.
    expect(renderStatic(<><Logo plain /><Mark size={32} /></>)).toMatchSnapshot()
  })
  it('docs page', () => {
    expect(renderStatic(<DocsPage page={page} />)).toMatchSnapshot()
  })
})
