// The browser side of hydrate.ts: the preloader's caps from the options or the markup, its requests and their timing,
// what the browser can do (a <dialog>, reduced motion or data), and images that fail to load.

import type { PreloadCaps } from "./model.js";
import { DEFAULT_CAPS, type Caps, type Env, type Timing } from "./preload.js";

/** The caps from the options, else the markup (none: the defaults; "off": null). */
export function preloadCaps(root: HTMLElement, option: boolean | PreloadCaps | undefined): Caps | null {
  if (option === false) return null;
  if (typeof option === "object" && option !== null) return sane({ ...DEFAULT_CAPS, ...definedOnly(option) });
  if (option === true) return { ...DEFAULT_CAPS };
  const attr = root.getAttribute("data-vg-preload");
  if (attr === null) return { ...DEFAULT_CAPS };
  if (attr === "off") return null;
  const caps: Caps = { ...DEFAULT_CAPS };
  for (const pair of attr.split(" ")) {
    const [k, v] = pair.split("=");
    if (k in caps && /^\d+$/.test(v ?? "")) caps[k as keyof Caps] = Number(v);
  }
  return sane(caps);
}

/** At least one request at once and at most 8, as buildModel enforces, so nothing can stall the reader's own
 * requests. */
function sane(caps: Caps): Caps {
  return { ...caps, parallel: Math.min(Math.max(Math.floor(caps.parallel) || 1, 1), 8) };
}

function definedOnly(o: PreloadCaps): Partial<Caps> {
  const out: Partial<Caps> = {};
  for (const [k, v] of Object.entries(o)) if (typeof v === "number") out[k as keyof Caps] = v;
  return out;
}

/** Save-Data, a 2G connection or prefers-reduced-data: only the shown tab's thumbnails. Chromium alone reports the
 * connection, so the preloader also measures its own requests (Preloader.slow). */
export function lowData(): boolean {
  const c = (navigator as { connection?: { saveData?: boolean; effectiveType?: string } }).connection;
  if (c?.saveData || /(^|-)2g$/.test(c?.effectiveType ?? "")) return true;
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-data: reduce)").matches;
}

/** The browser side of the preloader: an Image per request at low or high fetch priority, idle callbacks, and each
 * request's timing (Resource Timing for its bytes where the server allows, else the request's own clock). */
const REQUEST_TIMEOUT_MS = 30_000;

export function browserEnv(): Env {
  const clock = new Map<string, { start: number; end: number }>();
  const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());
  return {
    load(url, high) {
      const img = new Image();
      img.decoding = "async";
      (img as HTMLImageElement & { fetchPriority?: string }).fetchPriority = high ? "high" : "low";
      let settle: (ok: boolean) => void = () => {};
      const done = new Promise<boolean>((resolve) => (settle = resolve));
      const start = now();
      img.onload = () => {
        clock.set(url, { start, end: now() });
        settle(true);
      };
      img.onerror = () => settle(false);
      img.src = url;
      const cancel = () => {
        clearTimeout(timer);
        img.onload = img.onerror = null;
        img.removeAttribute("src");
        settle(false);
      };
      // A server that never answers doesn't hold a slot for good.
      const timer = setTimeout(cancel, REQUEST_TIMEOUT_MS);
      done.then(() => clearTimeout(timer));
      return { done, cancel };
    },
    later: (fn, ms) => void setTimeout(fn, ms),
    idle(fn) {
      if (typeof requestIdleCallback === "function") requestIdleCallback(() => fn(), { timeout: 2000 });
      else setTimeout(fn, 50);
    },
    timing(url): Timing | null {
      const own = clock.get(url);
      clock.delete(url);
      const entries =
        typeof performance !== "undefined" && performance.getEntriesByName ? performance.getEntriesByName(url) : [];
      const e = entries[entries.length - 1] as PerformanceResourceTiming | undefined;
      // Only this request's own entry: a memory-cache hit records none, and the page's earlier entry for the same
      // URL would date the request back to page load.
      if (e && e.responseEnd > 0 && (!own || e.startTime >= own.start - 1))
        return { start: e.startTime, end: e.responseEnd, bytes: e.encodedBodySize > 0 ? e.encodedBodySize : null };
      return own ? { ...own, bytes: null } : null;
    },
  };
}

export function canOpen(): boolean {
  return typeof HTMLDialogElement === "function" && typeof HTMLDialogElement.prototype.showModal === "function";
}

export function reducedMotion(): boolean {
  return matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** An image that can't load shows its description instead, in the same place. A thumbnail that can't load (a WebP
 * the browser can't decode: Safari before 16 on macOS 10.15 and earlier) is first tried once more as the original
 * behind it (data-src-full), whether it failed before hydration or after. */
export function watch(img: HTMLImageElement) {
  const retry = () => {
    const full = img.getAttribute("data-src-full");
    if (!full || img.getAttribute("src") === full) return false;
    img.addEventListener("error", fail, { once: true });
    img.setAttribute("src", full);
    return true;
  };
  const failed = () => {
    if (!retry()) fail();
  };
  const fail = () => {
    const span = document.createElement("span");
    span.className = "vg-img vg-missing";
    for (const name of ["data-vg-for", "data-vg-shown"]) {
      const v = img.getAttribute(name);
      if (v !== null) span.setAttribute(name, v);
    }
    span.textContent = img.alt;
    img.replaceWith(span);
  };
  if (img.complete && img.getAttribute("src") && img.naturalWidth === 0) failed();
  else img.addEventListener("error", failed, { once: true });
}

export const listOf = (value: string | null | undefined) => (value ?? "").split(" ").filter(Boolean);
export const toArray = <T extends Element>(list: NodeListOf<T>) => Array.prototype.slice.call(list) as T[];
