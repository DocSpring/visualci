import { Logo } from './Logo'
import { siteUrl } from '../lib/hosts'

/** The site's footer, on the landing page and every docs page: the logo and a line, link columns, and the copyright. */
export function SiteFooter() {
  const columns: { title: string; links: { label: string; href: string }[] }[] = [
    {
      title: 'Product',
      links: [
        { label: 'Agents', href: siteUrl('/#agents') },
        { label: 'Snapshot tests', href: siteUrl('/#snapshots') },
        { label: 'Page diffs', href: siteUrl('/#pages') },
        { label: 'Pricing', href: siteUrl('/#pricing') },
        { label: 'Compare', href: siteUrl('/compare/') },
        { label: 'Screenshots', href: siteUrl('/screenshots/') },
      ],
    },
    {
      title: 'Docs',
      links: [
        { label: 'Quick start', href: siteUrl('/docs/quick-start/') },
        { label: 'CI providers', href: siteUrl('/docs/ci/other/') },
        { label: 'Snapshot tests', href: siteUrl('/docs/snapshots/jest/') },
        { label: 'Self-hosting', href: siteUrl('/docs/self-hosting/') },
        { label: 'llms.txt', href: siteUrl('/llms.txt') },
      ],
    },
    {
      title: 'Company',
      links: [
        // Only once the blog has a published post (vite.config.ts); undefined in tests.
        ...(typeof __VISUALCI_BLOG__ !== 'undefined' && __VISUALCI_BLOG__ ? [{ label: 'Blog', href: siteUrl('/blog/') }] : []),
        { label: 'Changelog', href: siteUrl('/changelog/') },
        { label: 'GitHub', href: 'https://github.com/DocSpring/visualci' },
        { label: 'Support', href: 'mailto:support@visualci.com' },
        { label: 'Security', href: siteUrl('/security/') },
        { label: 'Subprocessors', href: siteUrl('/subprocessors/') },
        { label: 'Privacy', href: siteUrl('/privacy/') },
        { label: 'Terms', href: siteUrl('/terms/') },
      ],
    },
  ]
  return (
    <footer className="lp-footer">
      <div className="lp-wrap">
        <div className="site-footer">
          <div className="site-footer-brand">
            <Logo plain />
            <p>Visual and snapshot testing for AI agents.</p>
          </div>
          {columns.map((c) => (
            <nav key={c.title} className="site-footer-col" aria-label={c.title}>
              <p className="site-footer-title">{c.title}</p>
              <ul>
                {c.links.map((l) => (
                  <li key={l.label}>
                    <a href={l.href}>{l.label}</a>
                  </li>
                ))}
              </ul>
            </nav>
          ))}
        </div>
        <p className="site-footer-legal">© 2026 DocSpring, Inc.</p>
      </div>
    </footer>
  )
}
