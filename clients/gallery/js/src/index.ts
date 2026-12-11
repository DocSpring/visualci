// @visualci-com/gallery: a screenshots page from VisualCI's public gallery (https://visualci.com/docs/gallery/).
//
//   mount(el, { manifest })  fetches the manifest, renders the gallery into an empty element and hydrates it.
//   hydrate(el)              brings markup a server rendered (the Astro component, the Ruby gem, the Python package)
//                            to life.
//   load(options)            the manifest's model, for rendering at build time: it throws when the manifest can't be
//                            read or has nothing to show, so a static site's build fails instead of shipping an empty
//                            page.

import type { Model } from "./model.js";
import { render } from "./render.js";
import { hydrate, hydratedGallery, type Gallery } from "./hydrate.js";
import { load, type LoadOptions } from "./load.js";

export { buildModel, optionsJson, parseShot, slugify, TEXT_DEFAULTS } from "./model.js";
export { humanize } from "./humanize.js";
export type {
  Manifest,
  ManifestGroup,
  ManifestItem,
  ManifestVersion,
  Versions,
  Model,
  Group,
  Screen,
  Variant,
  Thumb,
  Options,
  PerDevice,
  PreloadCaps,
  Text,
  Size,
  Theme,
} from "./model.js";
export { render, escapeHtml } from "./render.js";
export { tabPages, type TabPage } from "./pages.js";
export { screenshot, screenshotMarkdown, type ScreenshotOptions } from "./screenshot.js";
export { hydrate, type Gallery, type HydrateOptions } from "./hydrate.js";
export { load, loadManifest, manifestUrl, type LoadOptions, type ManifestSource } from "./load.js";

/** What the element says when the manifest can't be read. A request with no answer at all (a TypeError from fetch,
 * not an HTTP error) is most often one a browser extension blocked: privacy filter lists block URLs that look like an
 * analytics script's. */
function loadError(e: unknown): string {
  const unanswered = e instanceof Error && e.cause instanceof TypeError;
  return unanswered
    ? "The screenshots couldn't be loaded. A browser extension, such as an ad blocker, may be blocking them."
    : "The screenshots couldn't be loaded.";
}

/** Renders the gallery into an empty element and hydrates it. When the manifest can't be read, the element says so
 * and the promise rejects. */
export async function mount(el: HTMLElement, options: LoadOptions): Promise<Gallery> {
  let model: Model;
  try {
    model = await load(options);
  } catch (e) {
    const p = document.createElement("p");
    p.className = "vg-error";
    p.textContent = loadError(e);
    el.replaceChildren(p);
    throw e;
  }
  // Mounting again replaces the gallery: the old one's listeners go first.
  const old = el.querySelector<HTMLElement>("[data-vg]");
  if (old) hydratedGallery(old)?.destroy();
  el.innerHTML = render(model);
  return hydrate(el);
}
