// Brings the contract's markup to life (contract/SPEC.md, "Behaviour"): one theme and one size for the whole gallery
// and its full-size view, tabs, the strip's scroll buttons, and the full-size view itself, a native <dialog> with
// previous and next. It reads only the markup, so it works the same on HTML a server rendered and on HTML mount()
// rendered. Without <dialog> (Safari before 15.4) each card stays a link to its image.
//
// Every attribute it reads or sets starts with data-vg-, so a site's own [data-theme] rules never reach the gallery.

import type { PreloadCaps, Size, Theme } from "./model.js";
import {
  DEFAULT_CAPS,
  Preloader,
  estimateBytes,
  neighbours,
  plan,
  tabItems,
  type Caps,
  type Env,
  type PlanCard,
  type PlanImage,
  type PlanTab,
  type Timing,
} from "./preload.js";

export interface Gallery {
  /** The gallery's element (the contract's `section.vg`). */
  root: HTMLElement;
  setTheme(theme: Theme): void;
  setSize(size: Size): void;
  /** Opens the full-size view of a screen by its key. */
  open(key: string): void;
  close(): void;
  /** Removes the listeners hydrate() added. */
  destroy(): void;
}

export interface HydrateOptions {
  /** Over the markup's data-vg-preload: false turns preloading off, an object sets its caps. */
  preload?: boolean | PreloadCaps;
  /** The loader, idle callback and timing source, for tests. */
  env?: Env;
}

const hydrated = new WeakMap<HTMLElement, Gallery>();

/** The caps from the options, else the markup (none: the defaults; "off": null). */
function preloadCaps(root: HTMLElement, option: boolean | PreloadCaps | undefined): Caps | null {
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
function lowData(): boolean {
  const c = (navigator as { connection?: { saveData?: boolean; effectiveType?: string } }).connection;
  if (c?.saveData || /(^|-)2g$/.test(c?.effectiveType ?? "")) return true;
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-data: reduce)").matches;
}

/** The browser side of the preloader: an Image per request at low or high fetch priority, idle callbacks, and each
 * request's timing (Resource Timing for its bytes where the server allows, else the request's own clock). */
const REQUEST_TIMEOUT_MS = 30_000;

function browserEnv(): Env {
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
      const entries = typeof performance !== "undefined" && performance.getEntriesByName ? performance.getEntriesByName(url) : [];
      const e = entries[entries.length - 1] as PerformanceResourceTiming | undefined;
      // Only this request's own entry: a memory-cache hit records none, and the page's earlier entry for the same
      // URL would date the request back to page load.
      if (e && e.responseEnd > 0 && (!own || e.startTime >= own.start - 1)) return { start: e.startTime, end: e.responseEnd, bytes: e.encodedBodySize > 0 ? e.encodedBodySize : null };
      return own ? { ...own, bytes: null } : null;
    },
  };
}

function pageTheme(): Theme {
  const set = document.documentElement.getAttribute("data-theme");
  if (set === "light" || set === "dark") return set;
  return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function canOpen(): boolean {
  return typeof HTMLDialogElement === "function" && typeof HTMLDialogElement.prototype.showModal === "function";
}

function reducedMotion(): boolean {
  return matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** An image that can't load shows its description instead, in the same place. */
function watch(img: HTMLImageElement) {
  const fail = () => {
    const span = document.createElement("span");
    span.className = "vg-img vg-missing";
    span.setAttribute("data-vg-size", img.getAttribute("data-vg-size") ?? "");
    span.setAttribute("data-vg-theme", img.getAttribute("data-vg-theme") ?? "");
    span.textContent = img.alt;
    img.replaceWith(span);
  };
  if (img.complete && img.getAttribute("src") && img.naturalWidth === 0) fail();
  else img.addEventListener("error", fail, { once: true });
}

const listOf = (value: string | null | undefined) => (value ?? "").split(" ").filter(Boolean);
const toArray = <T extends Element>(list: NodeListOf<T>) => Array.prototype.slice.call(list) as T[];

/** The gallery already hydrated on this element, if any. */
export function hydratedGallery(root: HTMLElement): Gallery | undefined {
  return hydrated.get(root);
}

/** Hydrates a gallery's markup: `el` is the contract's `section.vg`, or an element holding one. Hydrating twice
 * returns the first. */
export function hydrate(el: HTMLElement, options: HydrateOptions = {}): Gallery {
  const found = el.matches("[data-vg]") ? el : el.querySelector<HTMLElement>("[data-vg]");
  if (!found) throw new Error("hydrate: no gallery markup ([data-vg]) in this element");
  const root: HTMLElement = found;
  const existing = hydrated.get(root);
  if (existing) return existing;

  const box = root.querySelector<HTMLDialogElement>(".vg-box")!;
  const view = box.querySelector<HTMLElement>(".vg-box-view")!;
  const boxTitle = box.querySelector<HTMLElement>(".vg-box-title")!;
  const all = <T extends HTMLElement = HTMLElement>(selector: string) => toArray(root.querySelectorAll<T>(selector));
  const tabs = all<HTMLButtonElement>('[role="tab"]');
  const track = root.querySelector<HTMLElement>(".vg-track");
  const followsPage = root.getAttribute("data-vg-theme-source") === "page";
  let current: HTMLElement | null = null;
  let opener: HTMLElement | null = null;

  const theme = () => root.getAttribute("data-vg-theme") ?? "light";
  const size = () => root.getAttribute("data-vg-size") ?? "desktop";
  const panel = () => root.querySelector<HTMLElement>(".vg-panel:not([hidden])");
  const panelOf = (t: HTMLButtonElement) => all(".vg-panel").find((p) => p.id === t.getAttribute("aria-controls")) ?? null;
  const cardOf = (key: string, within: HTMLElement) =>
    toArray(within.querySelectorAll<HTMLElement>("[data-vg-screen]")).find((c) => c.getAttribute("data-vg-screen") === key) ?? null;
  const sizesOf = (el: Element | null) => listOf(el?.getAttribute("data-vg-sizes")) as Size[];
  /** The card's image for the gallery's theme and size. */
  const shownIn = (card: HTMLElement) =>
    card.querySelector<HTMLElement>(`.vg-img[data-vg-size="${size()}"][data-vg-theme~="${theme()}"]`);

  function sync() {
    // Each card links to the image it shows, so a middle click or a browser without <dialog> opens that one.
    for (const card of all(".vg-card")) {
      const img = shownIn(card);
      const src = img?.getAttribute("data-src-full") ?? img?.getAttribute("src");
      const link = card.querySelector<HTMLAnchorElement>("a.vg-thumb");
      if (link && src) link.setAttribute("href", src);
    }
    if (box.open && current) show(current);
  }

  function set(key: "theme" | "size", value: string) {
    root.setAttribute(`data-vg-${key}`, value);
    for (const b of all(`[data-vg-set-${key}]`)) {
      b.setAttribute("aria-pressed", String(b.getAttribute(`data-vg-set-${key}`) === value));
    }
    sync();
    if (!selecting) replan();
  }

  // The size the reader chose (phone to begin with on a narrow screen). A tab without it shows the size it has,
  // without changing the choice, so the next tab is back at the chosen size.
  let chosen: Size = matchMedia("(max-width: 47.99rem)").matches ? "phone" : "desktop";
  function fit() {
    const sizes = sizesOf(panel());
    set("size", sizes.length === 0 || sizes.indexOf(chosen) !== -1 ? chosen : sizes[0]);
  }

  let selecting = false;
  function select(tab: HTMLButtonElement, focus = false) {
    const changed = tab.getAttribute("aria-selected") !== "true";
    selecting = true;
    for (const t of tabs) {
      const on = t === tab;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      const p = panelOf(t);
      if (p) p.hidden = !on;
    }
    if (focus) tab.focus();
    fit();
    selecting = false;
    // A tab the reader opened loads first, at high priority: its fold, then the rest. Then the queue is planned
    // again from the new tab.
    if (preloader && changed) {
      const t = planTabs();
      preloader.jump(tabItems(t.tabs[t.current], theme() as Theme), true);
    }
    replan();
  }

  /** The cards the full-size view steps through: the shown panel's, at the gallery's size. */
  function cards(): HTMLElement[] {
    return all(".vg-panel:not([hidden]) .vg-card").filter((c) => sizesOf(c).indexOf(size() as Size) !== -1);
  }

  function show(card: HTMLElement) {
    current = card;
    boxTitle.textContent = card.querySelector(".vg-card-title")?.textContent ?? "";
    // The view's size buttons: only the sizes this screen has, so switching never shows nothing.
    const sizes = sizesOf(card);
    const boxSizes = box.querySelector<HTMLElement>(".vg-box-sizes");
    if (boxSizes) {
      boxSizes.hidden = sizes.length < 2;
      for (const b of toArray(boxSizes.querySelectorAll<HTMLElement>("[data-vg-set-size]"))) {
        b.hidden = sizes.indexOf(b.getAttribute("data-vg-set-size") as Size) === -1;
      }
    }
    const shown = shownIn(card);
    view.setAttribute("data-vg-size", size());
    // One screen's worth fits the view whole: a window (a group shown whole), a phone screen at most 2.4 times as
    // tall as it is wide, or a desktop one at most 0.8 times. A taller full-page capture scrolls. The dialog carries
    // the mark too, so its height is set without :has().
    const tall = Number(shown?.getAttribute("height")) / Number(shown?.getAttribute("width"));
    const whole =
      shown instanceof HTMLImageElement &&
      (card.getAttribute("data-vg-fit") === "contain" || tall <= (size() === "phone" ? 2.4 : 0.8));
    for (const el of [box, view]) {
      if (whole) el.setAttribute("data-vg-fit", "");
      else el.removeAttribute("data-vg-fit");
    }
    // A new element each time: reusing one keeps the previous picture on screen until the new one loads.
    view.replaceChildren();
    if (shown instanceof HTMLImageElement) {
      const big = document.createElement("img");
      // The original, not the card's thumbnail.
      const src = shown.getAttribute("data-src-full") ?? shown.getAttribute("src") ?? "";
      big.alt = shown.alt;
      // The image's own size from the markup (its .width is the thumbnail's rendered width).
      big.setAttribute("width", shown.getAttribute("width") ?? "");
      big.setAttribute("height", shown.getAttribute("height") ?? "");
      big.decoding = "async";
      const x2 = shown.getAttribute("data-src-2x");
      if (x2) {
        big.srcset = `${src} 1x, ${x2} 2x`;
        // A 2x copy that can't load: the 1x one.
        big.addEventListener("error", () => big.removeAttribute("srcset"), { once: true });
      }
      big.src = src;
      view.append(big);
    } else if (shown) {
      view.append(shown.cloneNode(true));
    }
    view.scrollTop = 0;
    // The screens either side, in the order the reader is likely to step.
    if (preloader && !light()) {
      const list = cards();
      const i = list.indexOf(card);
      if (i !== -1) preloader.jump(neighbours(list.map(planCard), i, theme() as Theme, hiDpi()).filter((n) => n.url !== ""), false);
    }
  }

  function open(card: HTMLElement) {
    // A screen without the gallery's size (opened by key) shows the size it has.
    const sizes = sizesOf(card);
    if (sizes.length && sizes.indexOf(size() as Size) === -1) set("size", sizes[0]);
    opener = card.querySelector<HTMLElement>("[data-vg-open]");
    show(card);
    if (!box.open) {
      box.showModal();
      lockPage();
    }
  }

  // The page behind the open view doesn't scroll. A page that had a scrollbar keeps its gutter, so it doesn't shift
  // sideways; a short page gets none.
  let unlock: (() => void) | null = null;
  function lockPage() {
    if (unlock) return;
    const html = document.documentElement;
    const before = [html.style.overflow, html.style.getPropertyValue("scrollbar-gutter")];
    if (html.scrollHeight > html.clientHeight) html.style.setProperty("scrollbar-gutter", "stable");
    html.style.overflow = "hidden";
    unlock = () => {
      html.style.overflow = before[0];
      if (before[1]) html.style.setProperty("scrollbar-gutter", before[1]);
      else html.style.removeProperty("scrollbar-gutter");
      unlock = null;
    };
  }

  function step(by: number) {
    const list = cards();
    if (!current || list.length === 0) return;
    const i = list.indexOf(current);
    // From a screen that isn't in the list (it lacks this size): the first or the last.
    const next = i === -1 ? (by > 0 ? 0 : list.length - 1) : (i + by + list.length) % list.length;
    show(list[next]);
  }

  function edges() {
    if (!track) return;
    const prev = root.querySelector<HTMLButtonElement>('[data-vg-scroll="-1"]');
    const next = root.querySelector<HTMLButtonElement>('[data-vg-scroll="1"]');
    if (prev) prev.disabled = track.scrollLeft <= 1;
    if (next) next.disabled = track.scrollLeft + track.clientWidth >= track.scrollWidth - 1;
  }

  // --- Preloading (preload.ts): the plan comes from the markup as it stands. ---
  const caps = preloadCaps(root, options.preload);
  let preloader: Preloader | null = null;
  const hiDpi = () => (typeof devicePixelRatio === "number" ? devicePixelRatio : 1) > 1;
  const num = (img: Element, name: string) => {
    const v = img.getAttribute(name);
    return v !== null && /^\d+$/.test(v) ? Number(v) : null;
  };
  function planImage(img: Element): PlanImage {
    const width = Number(img.getAttribute("width")) || 1;
    const height = Number(img.getAttribute("height")) || 1;
    const behind = img.getAttribute("data-src-full");
    const x2 = img.getAttribute("data-src-2x");
    // What the full-size view loads: the 2x copy on a high-density screen, else the original behind a thumbnail,
    // else nothing more (the card's image is the full one).
    const use2x = hiDpi() && x2 !== null;
    const tw = Math.min(width, 640);
    return {
      url: img.getAttribute("src") ?? "",
      full: use2x ? x2 : behind,
      width,
      height,
      bytes: num(img, "data-vg-bytes") ?? (behind ? estimateBytes(tw, Math.round((height * tw) / width)) : estimateBytes(width, height)),
      fullBytes: use2x
        ? num(img, "data-vg-2x-bytes") ?? estimateBytes(width * 2, height * 2)
        : num(img, "data-vg-full-bytes") ?? estimateBytes(width, height),
    };
  }
  const planCardAt = (card: HTMLElement, sz: string): PlanCard | null => {
    const imgs = toArray(card.querySelectorAll<HTMLElement>(`img.vg-img[data-vg-size="${sz}"]`));
    const light = imgs.find((i) => listOf(i.getAttribute("data-vg-theme")).indexOf("light") !== -1);
    const dark = imgs.find((i) => listOf(i.getAttribute("data-vg-theme")).indexOf("dark") !== -1);
    return light && dark ? { light: planImage(light), dark: planImage(dark) } : null;
  };
  const planCard = (card: HTMLElement) => planCardAt(card, size()) ?? { light: blank, dark: blank };
  const blank: PlanImage = { url: "", full: null, width: 1, height: 1, bytes: 0, fullBytes: 0 };
  /** The cards above the fold: in the viewport now. Other tabs can't be measured while hidden, so they're estimated
   * from the shown one (a phone card is about half as wide as a desktop one). */
  function planTabs(): { tabs: PlanTab[]; current: number } {
    const panels = tabs.length ? tabs.map(panelOf) : all(".vg-panel");
    const shown = panel();
    const current = Math.max(0, panels.indexOf(shown));
    const sizeOf = (p: HTMLElement | null) => {
      const sizes = sizesOf(p);
      return sizes.length === 0 || sizes.indexOf(chosen) !== -1 ? chosen : sizes[0];
    };
    const shownSize = size();
    let fold = 0;
    const tabsOut = panels.map((p, i) => {
      const sz = i === current ? shownSize : sizeOf(p);
      const els = p ? toArray(p.querySelectorAll<HTMLElement>(".vg-card")).filter((c) => sizesOf(c).indexOf(sz as Size) !== -1) : [];
      // Cards whose image failed (replaced by its description) have nothing to load.
      const pairs = els.map((el) => ({ el, card: planCardAt(el, sz) })).filter((x): x is { el: HTMLElement; card: PlanCard } => x.card !== null);
      if (i === current) {
        fold = pairs.filter(({ el }) => {
          const r = el.getBoundingClientRect();
          return r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth;
        }).length;
      }
      return { sz, cards: pairs.map((x) => x.card) };
    });
    const out = tabsOut.map((t, i) => {
      const f = i === current ? fold : t.sz === shownSize ? fold : t.sz === "phone" ? fold * 2 : Math.ceil(fold / 2);
      return { cards: t.cards, fold: Math.min(f, t.cards.length) };
    });
    return { tabs: out, current };
  }
  /** Save-Data, 2G, reduced data or a slow measured rate: the shown tab's thumbnails, and nothing else predicted. */
  const light = () => lowData() || !!preloader?.slow;
  function replan() {
    if (!preloader || !caps) return;
    const t = planTabs();
    preloader.setPlan(
      plan({
        tabs: t.tabs,
        current: t.current,
        theme: theme() as Theme,
        caps,
        mode: light() ? "light" : "full",
        hiDpi: hiDpi(),
        done: preloader.loaded(),
        spent: preloader.spent,
      }),
    );
  }
  const onIntent = (e: Event) => {
    const tab = (e.target as Element).closest?.<HTMLButtonElement>('[role="tab"]');
    if (!preloader || light() || !tab || !root.contains(tab) || tab.getAttribute("aria-selected") === "true") return;
    const t = planTabs();
    const i = tabs.indexOf(tab);
    if (i !== -1 && t.tabs[i]) preloader.hint(tabItems(t.tabs[i], theme() as Theme, true));
  };
  let destroyed = false;
  const env = options.env ?? browserEnv();
  const start = () => {
    if (destroyed || !caps || preloader) return;
    preloader = new Preloader(env, caps, () => replan());
    replan();
  };
  const onLoad = () => env.idle(start);

  const onClick = (e: MouseEvent) => {
    const target = e.target as Element;
    if (target === box) return box.close(); // the dimmed backdrop, outside the dialog's box
    const link = target.closest<HTMLAnchorElement>("a[data-vg-open]");
    if (link && root.contains(link)) {
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || !canOpen()) return;
      e.preventDefault();
      open(link.closest<HTMLElement>(".vg-card")!);
      return;
    }
    const b = target.closest<HTMLButtonElement>("button");
    if (!b || !root.contains(b)) return;
    const setTheme = b.getAttribute("data-vg-set-theme");
    const setSize = b.getAttribute("data-vg-set-size") as Size | null;
    const stepBy = b.getAttribute("data-vg-step");
    const scroll = b.getAttribute("data-vg-scroll");
    if (setTheme) set("theme", setTheme);
    else if (setSize) {
      chosen = setSize;
      set("size", setSize);
    } else if (stepBy) step(Number(stepBy));
    else if (scroll && track) {
      track.scrollBy({ left: Number(scroll) * track.clientWidth * 0.9, behavior: reducedMotion() ? "auto" : "smooth" });
    } else if (b.hasAttribute("data-vg-close")) box.close();
    else if (b.getAttribute("role") === "tab") select(b);
  };
  const onKey = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement;
    if (box.open && box.contains(target)) {
      if (e.key === "ArrowRight") step(1);
      else if (e.key === "ArrowLeft") step(-1);
      return;
    }
    if (target.getAttribute("role") !== "tab") return;
    const i = tabs.indexOf(target as HTMLButtonElement);
    const next =
      e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : e.key === "Home" ? 0 : e.key === "End" ? tabs.length - 1 : null;
    if (next === null || i === -1) return;
    e.preventDefault();
    select(tabs[(next + tabs.length) % tabs.length], true);
  };
  const onClose = () => {
    unlock?.();
    current = null;
    view.replaceChildren();
    if (opener?.isConnected) opener.focus();
    opener = null;
  };

  // A gallery without theme buttons follows the page: <html data-theme> as it changes, else the reader's setting.
  const scheme = matchMedia("(prefers-color-scheme: dark)");
  const onScheme = () => set("theme", pageTheme());
  let observer: MutationObserver | null = null;
  if (followsPage) {
    observer = new MutationObserver(onScheme);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    scheme.addEventListener?.("change", onScheme);
  }
  // The strip's buttons follow its width too (a rotated phone, a gallery that was hidden when it hydrated).
  const resize = track && typeof ResizeObserver === "function" ? new ResizeObserver(edges) : null;
  if (track && resize) resize.observe(track);

  root.addEventListener("click", onClick);
  if (caps) {
    root.addEventListener("pointerover", onIntent);
    root.addEventListener("focusin", onIntent);
    // After the page has loaded, in idle time: preloading never competes with the page itself.
    if (document.readyState === "complete") onLoad();
    else addEventListener("load", onLoad, { once: true });
  }
  root.addEventListener("keydown", onKey);
  box.addEventListener("close", onClose);
  track?.addEventListener("scroll", edges, { passive: true });
  for (const img of all<HTMLImageElement>("img.vg-img")) watch(img);

  set("theme", pageTheme());
  fit();
  edges();

  const gallery: Gallery = {
    root,
    setTheme: (t) => set("theme", t),
    setSize: (s) => {
      chosen = s;
      fit();
    },
    open: (key) => {
      for (const t of tabs) {
        const p = panelOf(t);
        if (p && cardOf(key, p)) select(t);
      }
      const shownPanel = panel();
      const card = shownPanel ? cardOf(key, shownPanel) : null;
      if (!card) throw new Error(`no screen "${key}" in this gallery`);
      open(card);
    },
    close: () => box.close(),
    destroy: () => {
      unlock?.();
      root.removeEventListener("click", onClick);
      root.removeEventListener("pointerover", onIntent);
      root.removeEventListener("focusin", onIntent);
      removeEventListener("load", onLoad);
      destroyed = true;
      preloader?.stop();
      preloader = null;
      root.removeEventListener("keydown", onKey);
      box.removeEventListener("close", onClose);
      track?.removeEventListener("scroll", edges);
      observer?.disconnect();
      resize?.disconnect();
      scheme.removeEventListener?.("change", onScheme);
      hydrated.delete(root);
    },
  };
  hydrated.set(root, gallery);
  return gallery;
}
