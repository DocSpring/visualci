// What the jsdom tests of hydrate() share: matchMedia answers the tests set, <dialog>'s modal methods (jsdom lacks
// them), a clean page after each test, a contract fixture's markup hydrated, and small event and query helpers.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, vi } from "vitest";
import { hydrate } from "../src/index.js";
import { hydratedGallery } from "../src/hydrate.js";

export const fixtures = join(import.meta.dirname, "../../contract/fixtures");
export const golden = (name: string) => readFileSync(join(fixtures, name, "gallery.html"), "utf8");

/** The media queries that match in the current test: set one to true in a test; cleared before each. */
export const media: Record<string, boolean> = {};
beforeEach(() => {
  for (const k of Object.keys(media)) delete media[k];
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: !!media[q],
    media: q,
    addEventListener() {},
    removeEventListener() {},
  }));
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    if (!this.open) return;
    this.removeAttribute("open");
    this.dispatchEvent(new Event("close"));
  };
  document.documentElement.removeAttribute("data-theme");
});
afterEach(() => {
  // Destroy every gallery the test hydrated: one left running keeps its preloader's idle start and timers, which fire
  // after the test file's DOM is gone ("HTMLImageElement is not defined").
  for (const el of document.body.querySelectorAll<HTMLElement>("*")) hydratedGallery(el)?.destroy();
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

/** A fixture's markup in a <main>, hydrated. */
export function page(name: string) {
  // Galleries read the URL (deep links): each page starts from one that names nothing.
  history.replaceState(null, "", "/page");
  document.body.innerHTML = `<main>${golden(name)}</main>`;
  return hydrate(document.querySelector("main")!);
}
export const q = <T extends Element = HTMLElement>(s: string) => document.querySelector<T>(s)!;
export const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];
export const click = (el: Element, init: MouseEventInit = {}) =>
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ...init }));
export const key = (el: Element, k: string) =>
  el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
