// Reading the manifest: shared by mount() in the browser and by build-time renderers (the Astro component).

import { buildModel, type Manifest, type Model, type Options } from "./model.js";

/** Where the manifest is and how to read it. */
export interface ManifestSource {
  /** The manifest's URL: `https://app.visualci.com/g/<org>/<project>.json`. */
  manifest: string;
  /** How long to wait for it, in milliseconds. Default 20000. */
  timeout?: number;
  /** How many times to try. Default 3. */
  attempts?: number;
  /** A fetch to use in place of the global one. */
  fetch?: typeof fetch;
}

export interface LoadOptions extends Options, ManifestSource {}

/** A signal that aborts after `ms` (AbortSignal.timeout is missing before Safari 16). */
function timeout(ms: number): AbortSignal {
  if (typeof AbortSignal.timeout === "function") return AbortSignal.timeout(ms);
  const controller = new AbortController();
  setTimeout(() => controller.abort(), ms);
  return controller.signal;
}

/** Fetches the manifest, parsed. Throws, naming the URL, when it can't be read. */
export async function loadManifest(options: ManifestSource): Promise<Manifest> {
  const get = options.fetch ?? fetch;
  const attempts = Math.max(1, options.attempts ?? 3);
  let last: unknown;
  let manifest: Manifest | undefined;
  for (let attempt = 1; attempt <= attempts; attempt++) {
    try {
      const res = await get(options.manifest, { signal: timeout(options.timeout ?? 20000) });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      manifest = (await res.json()) as Manifest;
      break;
    } catch (e) {
      last = e;
      if (attempt < attempts) await new Promise((r) => setTimeout(r, attempt * 1000));
    }
  }
  if (manifest === undefined) {
    throw new Error(
      `The screenshots gallery couldn't read ${options.manifest}: ${last instanceof Error ? last.message : String(last)}`,
    );
  }
  return manifest;
}

/** Fetches the manifest and builds its model. Throws, naming the URL, when it can't be read or shows nothing. */
export async function load(options: LoadOptions): Promise<Model> {
  const manifest = await loadManifest(options);
  try {
    return buildModel(manifest, options);
  } catch (e) {
    throw new Error(
      `The screenshots gallery can't show ${options.manifest}: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
}
