import { defineConfig, loadEnv } from 'vite'
import react from '@vitejs/plugin-react'
import { analytics } from './analytics'
import { latestCliSha256, latestCliVersion } from './scripts/cli-version.mjs'
import { hasBlog } from './scripts/has-blog.mjs'
import { buildHosts } from './scripts/hosts.mjs'

// The app (app/) listens on `SERVER_PORT`, so this proxy reads the same
// variable (5250, VisualCI's development port, when it isn't set). Hardcoding
// it would silently send every request to 5250 the moment anyone overrides it.
//
// `loadEnv` is Vite's own reader; the empty prefix takes shell variables too.
// It is used here for the dev server and the analytics switch only: nothing is exposed to the client.
export default defineConfig(async ({ mode, isSsrBuild }) => {
  const env = loadEnv(mode, '..', '')
  const backend = `http://127.0.0.1:${env.SERVER_PORT || '5250'}`

  return {
    plugins: [react(), analytics(env.VISUALCI_ANALYTICS === '1')],
    define: {
      __VISUALCI_BLOG__: JSON.stringify(hasBlog(env.VISUALCI_BLOG_DRAFTS === '1')),
      // The hosts the server-rendered site links to (scripts/hosts.mjs); the browser reads the meta tags instead
      __VISUALCI_HOSTS__: JSON.stringify(buildHosts(env)),
      // The CLI release the docs' snippets install (scripts/cli-version.mjs), for the add-to-CI step's copies of them
      __VISUALCI_CLI_VERSION__: JSON.stringify(await latestCliVersion()),
      __VISUALCI_CLI_SHA256__: JSON.stringify(await latestCliSha256()),
      // Browser errors go to Sentry from production builds only (src/lib/errors.ts)
      __VISUALCI_SENTRY__: JSON.stringify(env.VISUALCI_ANALYTICS === '1'),
    },
    // Three pages: the app (index.html), the landing page (landing.html) and the docs template (docs.html), which
    // scripts/prerender.mjs fills with server-rendered HTML. The SSR build (`vite build --ssr`) has one entry for each
    // prerendered page.
    build: {
      ...(isSsrBuild ? {} : { outDir: 'dist' }),
      // Source maps next to the bundles, for Sentry to read a browser error's stack from (the repository is public)
      sourcemap: !isSsrBuild,
      rollupOptions: {
        input: isSsrBuild
          ? ({ 'landing-server': 'src/landing-server.tsx', 'docs-server': 'src/docs-server.tsx' } as Record<string, string>)
          : ({ main: 'index.html', landing: 'landing.html', docs: 'docs.html' } as Record<string, string>),
        // React, the router and queries, which every page loads, in a chunk named for them: otherwise it takes the name of
        // a module that shares it, and the app's pages seemed to load the landing page (Landing-*.js, sc-11292)
        ...(isSsrBuild
          ? {}
          : { output: { codeSplitting: { groups: [{ name: 'vendor', test: /node_modules[\\/](react|react-dom|scheduler|@tanstack)[\\/]/ }] } } }),
      },
    },
    server: {
      port: Number(env.VITE_PORT || 5173),
      // Hostnames besides localhost the dev server answers to, e.g. VITE_ALLOWED_HOSTS=docspring-dev.hs for a shared
      // dev machine.
      allowedHosts: env.VITE_ALLOWED_HOSTS ? env.VITE_ALLOWED_HOSTS.split(',') : undefined,
      proxy: {
        '/api': backend,
        '/auth': backend,
        '/status': backend,
        '/g/': backend,
        // Images from MinIO for a browser on another machine (the server's VISUALCI_S3_PUBLIC_ENDPOINT is this origin): the
        // bucket's path goes to MinIO with the Host header kept, since presigned URLs are signed for this host.
        [`/${env.VISUALCI_S3_BUCKET || 'visualci-development'}/`]: { target: env.VISUALCI_S3_ENDPOINT || 'http://127.0.0.1:59000', changeOrigin: false },
      },
    },
  }
})
