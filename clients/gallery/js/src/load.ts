// Reading the manifest: shared by mount() in the browser and by build-time renderers (the Astro component).

import { buildModel, type Manifest, type Model, type Options } from "./model.js";

/** Where the manifest is and how to read it. */
export interface ManifestSource {
  /** The manifest's URL: `https://app.visualci.com/g/<org>/<project>/gallery.json`. */
  manifest: string;
  /** How long to wait for it, in milliseconds. Default 20000. */
  timeout?: number;
  /** How many times to try. Default 3. */
  attempts?: number;
  /** A fetch to use in place of the global one. */
  fetch?: typeof fetch;
  /** A version's label or key (`v2.0.0`): reads that version's manifest, for a page that always shows that release. */
  ref?: string | null;
}

/** The manifest to read: the main one, or with `ref`, that version's (`…/<project>/gallery@<key>.json`). The key is the
 * server's: ASCII lower case, each run of anything else one hyphen, none at either end. */
export function manifestUrl(manifest: string, ref?: string | null): string {
  if (ref === undefined || ref === null) return manifest;
  const key =
    typeof ref === "string"
      ? ref
          .replace(/[A-Z]/g, (c) => c.toLowerCase())
          .replace(/[^a-z0-9]+/g, "-")
          .replace(/^-+|-+$/g, "")
      : "";
  if (key === "" || key === "latest" || !manifest.endsWith(".json")) throw new Error("gallery option ref is invalid");
  return `${manifest.slice(0, -".json".length)}@${key}.json`;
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
  const url = manifestUrl(options.manifest, options.ref);
  const get = options.fetch ?? fetch;
  const attempts = Math.max(1, options.attempts ?? 3);
  let last: unknown;
  let manifest: Manifest | undefined;
  for (let attempt = 1; attempt <= attempts; attempt++) {
    try {
      const res = await get(url, { signal: timeout(options.timeout ?? 20000) });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      manifest = (await res.json()) as Manifest;
      break;
    } catch (e) {
      last = e;
      if (attempt < attempts) await new Promise((r) => setTimeout(r, attempt * 1000));
    }
  }
  if (manifest === undefined) {
    // The last failure is its cause: a TypeError when the request never got an answer (offline, or blocked).
    throw new Error(
      `The screenshots gallery couldn't read ${url}: ${last instanceof Error ? last.message : String(last)}`,
      { cause: last },
    );
  }
  return manifest;
}

/** Versions' manifests, read once per page. */
const versionManifests = new Map<string, Promise<Manifest>>();

/** A version's manifest, read once per page: one that couldn't be read is tried again on the next call. */
export function loadManifestOnce(url: string, get?: typeof fetch): Promise<Manifest> {
  let read = versionManifests.get(url);
  if (!read) {
    read = loadManifest({ manifest: url, fetch: get });
    versionManifests.set(url, read);
    read.catch(() => versionManifests.delete(url));
  }
  return read;
}

/** The gallery's own options, without where and how the manifest is read. */
function galleryOptions(options: LoadOptions): Options {
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(options)) {
    if (k !== "manifest" && k !== "timeout" && k !== "attempts" && k !== "fetch" && k !== "ref") out[k] = v;
  }
  return out as Options;
}

/** Fetches the manifest and builds its model. Throws, naming the URL, when it can't be read or shows nothing. */
export async function load(options: LoadOptions): Promise<Model> {
  const manifest = await loadManifest(options);
  try {
    return buildModel(manifest, galleryOptions(options));
  } catch (e) {
    throw new Error(
      `The screenshots gallery can't show ${manifestUrl(options.manifest, options.ref)}: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
}
