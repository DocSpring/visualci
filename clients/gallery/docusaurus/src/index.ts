// @visualci-com/gallery-docusaurus: the plugin. It reads each manifest in `manifests` when the site builds (or the dev
// server starts) and hands them to the Gallery component as the plugin's global data; it adds the library's
// stylesheet to every page. A manifest that can't be read fails the build, as does a gallery or a screenshot it
// can't show.
//
//   plugins: [["@visualci-com/gallery-docusaurus", { manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] }]]
//
// `pages` gives a gallery a page per group (path mode): `{path: "/screenshots", manifest, ...options}` adds
// /screenshots/<group> for each group, each with its own title, description and canonical URL, and /screenshots
// itself showing the first group (its canonical URL the first group's page).
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import type { LoadContext, Plugin } from "@docusaurus/types";
import { buildModel, loadManifest, tabPages, type Manifest, type Options } from "@visualci-com/gallery/render";

/** A gallery with a page per group: where its pages go, its manifest, and the gallery's options. */
export interface GalleryPages extends Options {
  /** The pages' base: `/screenshots` gives /screenshots/web, /screenshots/iphone and /screenshots itself. */
  path: string;
  /** The manifest's URL; the plugin reads it with the others. */
  manifest: string;
}

export interface PluginOptions {
  /** The manifests the site's galleries show: `https://app.visualci.com/g/<org>/<project>/gallery.json`. */
  manifests: string[];
  /** How long to wait for each, in milliseconds. Default 20000. */
  timeout?: number;
  /** How many times to try. Default 3. */
  attempts?: number;
  /** A fetch to use in place of the global one. */
  fetch?: typeof fetch;
  /** Galleries with a page per group. */
  pages?: GalleryPages[];
}

/** What the Gallery component reads: each manifest, parsed, by its URL. */
export interface GlobalData {
  manifests: Record<string, Manifest>;
}

export const PLUGIN_NAME = "@visualci-com/gallery-docusaurus";

/** Reads one manifest with loadManifest()'s retries (it throws when the manifest can't be read), keeping the parsed
 * JSON for the components to render with each one's own options: a gallery or a screenshot checks what it shows. */
function read(url: string, options: PluginOptions): Promise<Manifest> {
  return loadManifest({ manifest: url, timeout: options.timeout, attempts: options.attempts, fetch: options.fetch });
}

export default function visualciGallery(_context: LoadContext, options: PluginOptions): Plugin<GlobalData> {
  const pages = options?.pages ?? [];
  const listed = options?.manifests ?? [];
  if (!Array.isArray(listed) || !listed.every((m) => typeof m === "string") || !Array.isArray(pages)) {
    throw new Error(`${PLUGIN_NAME}: set manifests to the gallery manifest URLs the site shows`);
  }
  const manifests = [...new Set([...listed, ...pages.map((p) => p.manifest)])];
  if (manifests.length === 0)
    throw new Error(`${PLUGIN_NAME}: set manifests to the gallery manifest URLs the site shows`);
  return {
    name: PLUGIN_NAME,
    async loadContent() {
      const read_ = await Promise.all(manifests.map(async (url) => [url, await read(url, options)] as const));
      return { manifests: Object.fromEntries(read_) };
    },
    async contentLoaded({ content, actions }) {
      actions.setGlobalData(content);
      const component = fileURLToPath(new URL("./GalleryPage.js", import.meta.url));
      for (const { path, manifest, ...gallery } of pages) {
        const model = buildModel(content.manifests[manifest], { ...gallery, tabPaths: path });
        const each = tabPages(model);
        for (const [at, page] of [
          [model.tabPaths || "/", each[0]] as const,
          ...each.map((p) => [p.path, p] as const),
        ]) {
          const props = { page, gallery: { ...gallery, manifest, tabPaths: path, group: page.group } };
          actions.addRoute({ path: at, exact: true, component, props });
        }
      }
    },
    getClientModules() {
      return [createRequire(import.meta.url).resolve("@visualci-com/gallery/gallery.css")];
    },
  };
}
