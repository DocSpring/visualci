import type { Plugin } from 'vite'

// index.html's script leaves the setup checklist out (lib/eager, scripts/js-budget.mjs), and its chunk would be
// fetched only once that script has run: on a newcomer's first, cold load, a second later than the rest of the page.
// So the built index.html preloads the chunk from its first bytes, but only while this browser hasn't seen an
// organization with a project (lib/newcomer.ts): everyone else skips the download. The server hashes this inline script
// into its Content-Security-Policy like the others (app/src/http/security.rs).
const MODULE = '/src/components/SetupChecklist.tsx'
const KEY = 'vci-set-up'

export function setupPreload(): Plugin {
  return {
    name: 'visualci-setup-preload',
    apply: 'build',
    transformIndexHtml: {
      order: 'post',
      handler(html, { filename, bundle }) {
        if (!filename.endsWith('/index.html') || !bundle) return html
        const chunk = Object.values(bundle).find((c) => c.type === 'chunk' && c.facadeModuleId?.endsWith(MODULE))
        // A renamed or merged module must not drop the preload unnoticed
        if (!chunk) throw new Error(`setup-preload: no chunk for ${MODULE}`)
        const script = `<script>
      try {
        if (!localStorage.getItem('${KEY}')) {
          var l = document.createElement('link')
          l.rel = 'modulepreload'
          l.href = '/${chunk.fileName}'
          document.head.appendChild(l)
        }
      } catch (e) {}
    </script>`
        return html.replace('</head>', `  ${script}\n  </head>`)
      },
    },
  }
}
