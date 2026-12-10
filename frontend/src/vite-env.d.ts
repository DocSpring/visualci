/// <reference types="vite/client" />

/** Set by vite.config.ts: whether the blog has a published post, so the footer links /blog/ only then. */
declare const __VISUALCI_BLOG__: boolean
/** Set by vite.config.ts: the CLI release the docs' snippets install (scripts/cli-version.mjs). */
declare const __VISUALCI_CLI_VERSION__: string
declare const __VISUALCI_CLI_SHA256__: string
declare const __VISUALCI_HOSTS__: { site: string; app: string; api: string; mcp: string }
/** Whether this build reports browser errors to Sentry (lib/errors.ts): VISUALCI_ANALYTICS=1, production builds. */
declare const __VISUALCI_SENTRY__: boolean
/** Set by vite.config.ts: the homepage's "Used in CI by" row (scripts/trusted-by.mjs), empty while it lists only our own. */
declare const __VISUALCI_TRUSTED_BY__: import('./lib/trustedBy').TrustedProject[]
