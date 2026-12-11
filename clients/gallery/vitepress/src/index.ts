// @visualci-com/gallery-vitepress: the Vite plugin. It reads each manifest in `manifests` when the site builds (or the dev
// server starts) and serves them to the Gallery component as the module virtual:visualci-gallery. A manifest that
// can't be read fails the build, as does a gallery or a screenshot it can't show.
//
//   // .vitepress/config.ts
//   vite: { plugins: [visualciGallery({ manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] })] }
import type { Plugin } from "vite";
import { loadManifest, type Manifest } from "@visualci-com/gallery/render";

export interface PluginOptions {
  /** The manifests the site's galleries show: `https://app.visualci.com/g/<org>/<project>/gallery.json`. */
  manifests: string[];
  /** How long to wait for each, in milliseconds. Default 20000. */
  timeout?: number;
  /** How many times to try. Default 3. */
  attempts?: number;
  /** A fetch to use in place of the global one. */
  fetch?: typeof fetch;
}

const PACKAGE = "@visualci-com/gallery-vitepress";
const ID = "virtual:visualci-gallery";
const RESOLVED = `\0${ID}`;

/** Reads one manifest with loadManifest()'s retries (it throws when the manifest can't be read), keeping the parsed
 * JSON for the components to render with each one's own options: a gallery or a screenshot checks what it shows. */
function read(url: string, options: PluginOptions): Promise<Manifest> {
  return loadManifest({ manifest: url, timeout: options.timeout, attempts: options.attempts, fetch: options.fetch });
}

export function visualciGallery(options: PluginOptions): Plugin {
  const manifests = options?.manifests;
  if (!Array.isArray(manifests) || manifests.length === 0 || !manifests.every((m) => typeof m === "string")) {
    throw new Error(`${PACKAGE}: set manifests to the gallery manifest URLs the site shows`);
  }
  // Read once, when the build starts (so a manifest that can't be read fails it at once), and served from then on.
  let loaded: Promise<Record<string, Manifest>> | undefined;
  const all = () =>
    (loaded ??= Promise.all(manifests.map(async (url) => [url, await read(url, options)] as const)).then(
      Object.fromEntries,
    ));
  return {
    name: PACKAGE,
    // The component imports the virtual module, so Vite must bundle it for the server build and leave it out of the
    // dev server's dependency pre-bundling, which can't see virtual modules.
    config: () => ({ ssr: { noExternal: [PACKAGE] }, optimizeDeps: { exclude: [PACKAGE] } }),
    async buildStart() {
      await all();
    },
    resolveId: (id) => (id === ID ? RESOLVED : undefined),
    async load(id) {
      if (id !== RESOLVED) return undefined;
      return `export default ${JSON.stringify({ manifests: await all() })};`;
    },
  };
}

export default visualciGallery;
export { galleryPageData, galleryPaths, type GalleryParams } from "./paths.js";
