// visualci-gallery-docusaurus: the plugin. It reads each manifest in `manifests` when the site builds (or the dev
// server starts) and hands them to the Gallery component as the plugin's global data; it adds the library's
// stylesheet to every page. A manifest that can't be read, or has nothing to show, fails the build.
//
//   plugins: [["visualci-gallery-docusaurus", { manifests: ["https://app.visualci.com/g/acme/web.json"] }]]
import { createRequire } from "node:module";
import type { LoadContext, Plugin } from "@docusaurus/types";
import { load, type Manifest } from "visualci-gallery/render";

export interface PluginOptions {
  /** The manifests the site's galleries show: `https://app.visualci.com/g/<org>/<project>.json`. */
  manifests: string[];
  /** How long to wait for each, in milliseconds. Default 20000. */
  timeout?: number;
  /** How many times to try. Default 3. */
  attempts?: number;
  /** A fetch to use in place of the global one. */
  fetch?: typeof fetch;
}

/** What the Gallery component reads: each manifest, parsed, by its URL. */
export interface GlobalData {
  manifests: Record<string, Manifest>;
}

export const PLUGIN_NAME = "visualci-gallery-docusaurus";

/** Reads one manifest with load()'s retries and checks (it throws when the manifest can't be read or shows nothing),
 * keeping the parsed JSON for the component to render with each gallery's own options. */
async function read(url: string, options: PluginOptions): Promise<Manifest> {
  const get = options.fetch ?? fetch;
  let manifest: Manifest | undefined;
  await load({
    manifest: url,
    timeout: options.timeout,
    attempts: options.attempts,
    fetch: async (input, init) => {
      const res = await get(input, init);
      if (res.ok)
        manifest = (await res
          .clone()
          .json()
          .catch(() => undefined)) as Manifest | undefined;
      return res;
    },
  });
  return manifest!;
}

export default function visualciGallery(_context: LoadContext, options: PluginOptions): Plugin<GlobalData> {
  const manifests = options?.manifests;
  if (!Array.isArray(manifests) || manifests.length === 0 || !manifests.every((m) => typeof m === "string")) {
    throw new Error(`${PLUGIN_NAME}: set manifests to the gallery manifest URLs the site shows`);
  }
  return {
    name: PLUGIN_NAME,
    async loadContent() {
      const read_ = await Promise.all(manifests.map(async (url) => [url, await read(url, options)] as const));
      return { manifests: Object.fromEntries(read_) };
    },
    async contentLoaded({ content, actions }) {
      actions.setGlobalData(content);
    },
    getClientModules() {
      return [createRequire(import.meta.url).resolve("visualci-gallery/gallery.css")];
    },
  };
}
