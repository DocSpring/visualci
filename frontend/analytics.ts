import type { Plugin } from 'vite'

// Plausible (DocSpring's self-hosted instance at pa.docspring.com), one site for the marketing pages and one for the
// app, each snippet exactly as Plausible gives it. Only production builds get them: CI's site and image builds set
// VISUALCI_ANALYTICS=1, so dev servers, local previews and CI's screenshot build send nothing.
const snippet = (id: string) => `<!-- Privacy-friendly analytics by Plausible -->
<script async src="https://pa.docspring.com/js/${id}.js"></script>
<script>
  window.plausible=window.plausible||function(){(plausible.q=plausible.q||[]).push(arguments)},plausible.init=plausible.init||function(i){plausible.o=i||{}};
  plausible.init()
</script>`

/** The marketing site: landing.html and docs.html, the template of every docs, privacy and terms page. */
export const SITE_SCRIPT = 'pa-Oue-ZcBkMZOgGWyf-RjLi'
/** The app on app.visualci.com: index.html. */
export const APP_SCRIPT = 'pa-wNL8dLjkbU9hzu_qzvaIT'

/** `enabled`: VISUALCI_ANALYTICS is 1 (vite.config.ts reads it with loadEnv). */
export function analytics(enabled: boolean): Plugin {
  return {
    name: 'visualci-analytics',
    apply: 'build',
    transformIndexHtml(html, { filename }) {
      if (!enabled) return html
      const id = filename.endsWith('/index.html') ? APP_SCRIPT : SITE_SCRIPT
      return html.replace('</head>', `${snippet(id)}\n  </head>`)
    },
  }
}
