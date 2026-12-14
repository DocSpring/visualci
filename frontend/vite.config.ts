import { defineConfig, loadEnv } from 'vite'
import react from '@vitejs/plugin-react'
import { analytics } from './analytics'
import { setupPreload } from './setup-preload'
import { latestCliSha256, latestCliVersion } from './scripts/cli-version.mjs'
import { hasBlog } from './scripts/has-blog.mjs'
import { iconWeights } from './scripts/icon-weights.mjs'
import { buildHosts } from './scripts/hosts.mjs'
import { trustedBy } from './scripts/trusted-by.mjs'
import { sharedChunks } from './scripts/shared-chunks.mjs'

// The app (app/) listens on `SERVER_PORT`, so this proxy reads the same
// variable (5250, VisualCI's development port, when it isn't set). Hardcoding
// it would silently send every request to 5250 the moment anyone overrides it.
//
// `loadEnv` is Vite's own reader; the empty prefix takes shell variables too.
// It is used here for the dev server and the analytics switch only: nothing is exposed to the client.
export default defineConfig(async ({ mode, isSsrBuild }) => {
  const env = loadEnv(mode, '..', '')
  const backend = `http://127.0.0.1:${env.SERVER_PORT || '5250'}`

  // `vite build --mode review`: `visualci review`'s screens (local.html, sc-12046), built into dist-local/ for the CLI to
  // embed. No analytics, error reporting, service worker or source maps: it runs offline on 127.0.0.1.
  const local = mode === 'review' || mode === 'report'
  // `vite build --mode report` (after review's, in `pnpm build:local`): the same screens for `visualci report`, in
  // dist-local/report/ as one script and one stylesheet with the fonts inside, which the CLI puts into a single HTML file
  // (or a zip). No public files: a report needs none.
  const report = mode === 'report'
  return {
    plugins: local ? [react(), iconWeights()] : [react(), analytics(env.VISUALCI_ANALYTICS === '1'), iconWeights(), setupPreload()],
    define: {
      __VISUALCI_BLOG__: JSON.stringify(hasBlog(env.VISUALCI_BLOG_DRAFTS === '1')),
      // The hosts the server-rendered site links to (scripts/hosts.mjs); the browser reads the meta tags instead
      __VISUALCI_HOSTS__: JSON.stringify(buildHosts(env)),
      // The CLI release the docs' snippets install (scripts/cli-version.mjs), for the add-to-CI step's copies of them.
      // `visualci review`'s and `report`'s screens have no add-to-CI step, so they never ask GitHub: the release's ui
      // job built them with no token and a rate-limited answer stopped CLI 0.2.97's release (13 Dec 2026).
      __VISUALCI_CLI_VERSION__: JSON.stringify(local ? 'x.y.z' : await latestCliVersion()),
      __VISUALCI_CLI_SHA256__: JSON.stringify(local ? '0'.repeat(64) : await latestCliSha256()),
      // The homepage's "Used in CI by" row (scripts/trusted-by.mjs): empty while the list holds only our own projects
      __VISUALCI_TRUSTED_BY__: JSON.stringify(await trustedBy()),
      // Browser errors go to Sentry from production builds only (src/lib/errors.ts)
      __VISUALCI_SENTRY__: JSON.stringify(!local && env.VISUALCI_ANALYTICS === '1'),
    },
    // Three pages: the app (index.html), the landing page (landing.html) and the docs template (docs.html), which
    // scripts/prerender.mjs fills with server-rendered HTML. The SSR build (`vite build --ssr`) has one entry for each
    // prerendered page.
    ...(report ? { publicDir: false as const } : {}),
    build: report
      ? {
          outDir: 'dist-local/report',
          emptyOutDir: true,
          sourcemap: false,
          cssCodeSplit: false,
          assetsInlineLimit: 100_000_000,
          // One script on purpose: a page opened from a file can't load others
          chunkSizeWarningLimit: 2_000,
          rollupOptions: { input: { local: 'local.html' }, output: { inlineDynamicImports: true } },
        }
      : local ? { outDir: 'dist-local', emptyOutDir: true, sourcemap: false, rollupOptions: { input: { local: 'local.html' } } } : {
      ...(isSsrBuild ? {} : { outDir: 'dist' }),
      // Source maps next to the bundles, for Sentry to read a browser error's stack from (the repository is public)
      sourcemap: !isSsrBuild,
      // Which chunks each page loads first (.vite/manifest.json), for their budget (scripts/js-budget.mjs)
      manifest: !isSsrBuild,
      rollupOptions: {
        input: isSsrBuild
          ? ({ 'landing-server': 'src/landing-server.tsx', 'docs-server': 'src/docs-server.tsx' } as Record<string, string>)
          : ({ main: 'index.html', landing: 'landing.html', docs: 'docs.html' } as Record<string, string>),
        // A chunk the pages share takes the name of one module in it, so app pages seemed to load the landing page
        // (Landing-*.js) and a 65 KB theme switch (ThemeToggle-*.js, really Sentry, icons and the API hooks): sc-11292.
        // React, which every page loads, is vendor-*.js; queries (the site pages ask who's signed in) are query-*.js;
        // the router, which only the app uses, is router-*.js; other shared code is shared-*.js. One vendor chunk gave
        // the landing page and the docs the router too (sc-12734). (Not Sentry: only the app reports errors, and in
        // vendor the landing page and the docs loaded all of it.)
        ...(isSsrBuild
          ? {}
          : {
              output: {
                codeSplitting: {
                  groups: [
                    { name: 'vendor', test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/ },
                    { name: 'query', test: /node_modules[\\/]@tanstack[\\/](react-query|query-core)[\\/]/ },
                    { name: 'router', test: /node_modules[\\/](@tanstack[\\/](react-router|router-core|history|store|react-store)|use-sync-external-store)[\\/]/ },
                    // The rest of what the pages load at the start, by which pages load it, so a lazy page's imports
                    // don't cut it into more chunks (scripts/shared-chunks.mjs)
                    sharedChunks(),
                  ],
                },
                // A chunk with a module of its own (a page or a component loaded when it shows) keeps that module's name
                chunkFileNames: (chunk: { name: string; facadeModuleId: string | null }) =>
                  `assets/${chunk.facadeModuleId || ['vendor', 'query', 'router'].includes(chunk.name) ? '[name]' : 'shared'}-[hash].js`,
              },
            }),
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
