// Brings the contract's markup to life (contract/SPEC.md, "Behaviour"): one choice of each dimension's value (theme,
// size, and any a site adds) for the whole gallery and its full-size view, the switches (buttons, or a select-only
// combobox for four values or more), tabs, the strip's scroll buttons, and the full-size view itself, a native <dialog> with
// previous and next. It reads only the markup, so it works the same on HTML a server rendered and on HTML mount()
// rendered. Without <dialog> (Safari before 15.4) each card stays a link to its image.
//
// Every attribute it reads or sets starts with data-vg-, so a site's own [data-theme] rules never reach the gallery.

import { buildModel, type Manifest, type Options, type PreloadCaps } from "./model.js";
import { render } from "./render.js";
import { loadManifest } from "./load.js";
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
  /** Chooses a dimension's value, as its switch does: `set("theme", "dark")`, `set("size", "phone")`. */
  set(dimension: string, value: string): void;
  setTheme(theme: string): void;
  setSize(size: string): void;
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
  /** A fetch for versions' manifests, in place of the global one. */
  fetch?: typeof fetch;
}

/** What a version's gallery takes over from the one it replaces: the tab, the values and the search, or (from a
 * link) nothing, so the link is read again. */
interface Carry {
  tab: string | null;
  choice: Record<string, string>;
  search: string;
  fromLink: boolean;
  /** Whether the reader was on the Version switch, which then gets the focus back. */
  focus: boolean;
}

const hydrated = new WeakMap<HTMLElement, Gallery>();
/** The version each gallery's markup was rendered with, kept across the versions shown in its place. */
const startVersions = new WeakMap<HTMLElement, string>();
/** Versions' manifests, read once per page. */
const manifests = new Map<string, Promise<Manifest>>();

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
    for (const name of ["data-vg-for", "data-vg-shown"]) {
      const v = img.getAttribute(name);
      if (v !== null) span.setAttribute(name, v);
    }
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
  return hydrateWith(el, options, null);
}

function hydrateWith(el: HTMLElement, options: HydrateOptions, carry: Carry | null): Gallery {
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

  // The dimensions, from the section: `key:missing:value,value …`, and the sizes whose images are portrait.
  type Choice = Record<string, string>;
  const dims = listOf(root.getAttribute("data-vg-dims")).map((d) => {
    const [key, missing, values] = d.split(":");
    return { key, missing, values: (values ?? "").split(",").filter(Boolean) };
  });
  const portrait = listOf(root.getAttribute("data-vg-portrait"));
  const comboOf = (c: Choice) => dims.map((d) => c[d.key]).join(".");
  const parse = (combo: string): Choice => {
    const keys = combo.split(".");
    const out: Choice = {};
    dims.forEach((d, i) => (out[d.key] = keys[i]));
    return out;
  };
  const imagesOf = (el: Element) => toArray(el.querySelectorAll<HTMLElement>(".vg-img"));
  const combosOf = (img: Element) => listOf(img.getAttribute("data-vg-for"));
  /** The values some of an element's images are, per dimension, in each dimension's order. */
  function valuesIn(el: Element): Record<string, string[]> {
    const seen = imagesOf(el).flatMap((i) => combosOf(i).map(parse));
    const out: Record<string, string[]> = {};
    for (const d of dims) out[d.key] = d.values.filter((v) => seen.some((c) => c[d.key] === v));
    return out;
  }
  const valuesCache = new Map<Element, Record<string, string[]>>();
  const values = (el: Element) => {
    let v = valuesCache.get(el);
    if (!v) valuesCache.set(el, (v = valuesIn(el)));
    return v;
  };
  /** A tab's values: the choice's when the group has them, else its first. */
  function effective(el: Element, choice: Choice): Choice {
    const own = values(el);
    const out: Choice = {};
    for (const d of dims)
      out[d.key] = own[d.key].indexOf(choice[d.key]) !== -1 || own[d.key].length === 0 ? choice[d.key] : own[d.key][0];
    return out;
  }
  /** A card's combination: its own first value of each dimension (but a "hide" one) it lacks the chosen one of. */
  function cardCombo(card: HTMLElement, c: Choice): Choice {
    const own = values(card);
    const combos = imagesOf(card).flatMap((i) => combosOf(i).map(parse));
    const out: Choice = { ...c };
    for (const d of dims) {
      if (d.missing === "hide" || own[d.key].indexOf(c[d.key]) !== -1) continue;
      const match = combos.find((x) => dims.every((e) => e.key === d.key || x[e.key] === out[e.key]));
      out[d.key] = match ? match[d.key] : own[d.key][0];
    }
    return out;
  }
  const isOff = (card: HTMLElement, c: Choice) =>
    dims.some((d) => d.missing === "hide" && values(card)[d.key].indexOf(c[d.key]) === -1);
  const imageFor = (card: HTMLElement, c: Choice) => {
    const want = comboOf(cardCombo(card, c));
    return imagesOf(card).find((i) => combosOf(i).indexOf(want) !== -1) ?? null;
  };
  const shapeOf = (sz: string) => (portrait.indexOf(sz) !== -1 ? "portrait" : "landscape");

  // The reader's choice. The first: the first tab's first values (the strip's: the first any card has); the theme
  // from the page when the gallery has it; a portrait size on a narrow screen.
  const firstPanel = root.querySelector<HTMLElement>(".vg-panel");
  const everything = valuesIn(root);
  const choice: Choice = {};
  for (const d of dims) {
    const own = firstPanel ? values(firstPanel)[d.key] : [];
    choice[d.key] = own[0] ?? everything[d.key][0] ?? d.values[0];
  }
  const themeFrom = (t: string) => ((everything.theme ?? []).indexOf(t) !== -1 ? t : null);
  function pageChoice(): string | null {
    const set = document.documentElement.getAttribute("data-theme");
    if (set && themeFrom(set)) return set;
    return themeFrom(matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  }
  if (everything.theme) choice.theme = pageChoice() ?? choice.theme;
  if (matchMedia("(max-width: 47.99rem)").matches) {
    // The last portrait size: sizes go from the widest down, so it's the phone's.
    const narrow = (everything.size ?? []).filter((v) => portrait.indexOf(v) !== -1).pop();
    if (narrow) choice.size = narrow;
  }

  const panel = () => root.querySelector<HTMLElement>(".vg-panel:not([hidden])");
  const panelOf = (t: HTMLButtonElement) =>
    all(".vg-panel").find((p) => p.id === t.getAttribute("aria-controls")) ?? null;
  const cardOf = (key: string, within: HTMLElement) =>
    toArray(within.querySelectorAll<HTMLElement>("[data-vg-screen]")).find(
      (c) => c.getAttribute("data-vg-screen") === key,
    ) ?? null;
  const theme = () => {
    const p = panel();
    return p ? effective(p, choice).theme : choice.theme;
  };

  /** A switch shows `value` as chosen and offers only `offer` (hiding itself with fewer than two). */
  function showSwitch(sw: HTMLElement, value: string, offer: string[] | null) {
    const options = toArray(sw.querySelectorAll<HTMLElement>("[data-vg-set]"));
    let visible = 0;
    for (const o of options) {
      const v = o.getAttribute("data-vg-set")!;
      const on = v === value;
      if (o.getAttribute("role") === "option") o.setAttribute("aria-selected", String(on));
      else o.setAttribute("aria-pressed", String(on));
      if (offer) o.hidden = offer.indexOf(v) === -1;
      if (!o.hidden) visible++;
      if (on) {
        const button = sw.querySelector<HTMLElement>(".vg-combo-button");
        if (button) button.textContent = o.textContent;
      }
    }
    if (offer) sw.hidden = visible < 2;
  }

  /** Marks what each tab shows for the choice: the cards that are off, each card's image and link, the switches. */
  function sync() {
    for (const p of all(".vg-panel")) {
      const eff = effective(p, choice);
      p.setAttribute("data-vg-shape", shapeOf(eff.size));
      for (const card of toArray(p.querySelectorAll<HTMLElement>(".vg-card"))) {
        if (isOff(card, eff)) card.setAttribute("data-vg-off", "");
        else card.removeAttribute("data-vg-off");
        const img = imageFor(card, eff);
        for (const i of imagesOf(card)) {
          if (i === img) i.setAttribute("data-vg-shown", "");
          else i.removeAttribute("data-vg-shown");
        }
        // Each card links to the image it shows, so a middle click or a browser without <dialog> opens that one.
        const src = img?.getAttribute("data-src-full") ?? img?.getAttribute("src");
        const link = card.querySelector<HTMLAnchorElement>("a.vg-thumb");
        if (link && src) link.setAttribute("href", src);
      }
      for (const sw of toArray(p.querySelectorAll<HTMLElement>(".vg-bar [data-vg-dim]")))
        showSwitch(sw, eff[sw.getAttribute("data-vg-dim")!], null);
    }
    // The shown tab's theme and size, for a site's own CSS and scripts.
    root.setAttribute("data-vg-theme", theme());
    const p = panel();
    if (choice.size !== undefined) root.setAttribute("data-vg-size", p ? effective(p, choice).size : choice.size);
    if (box.open && current) show(current);
    else writeLink();
  }

  function set(key: string, value: string) {
    if (key === "@version") {
      showVersion(value, false);
      return;
    }
    if (!dims.some((d) => d.key === key)) return;
    choice[key] = value;
    sync();
    if (searchBox?.value) filter();
    if (!selecting) replan();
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
    sync();
    selecting = false;
    // A tab the reader opened loads first, at high priority: its fold, then the rest. Then the queue is planned
    // again from the new tab.
    if (preloader && changed) {
      const t = planTabs();
      preloader.jump(tabItems(t.tabs[t.current], theme()), true);
    }
    replan();
  }

  /** The cards the full-size view steps through: the shown tab's, those it shows. */
  function cards(): HTMLElement[] {
    return all(".vg-panel:not([hidden]) .vg-card").filter(
      (c) => !c.hasAttribute("data-vg-off") && !c.hasAttribute("data-vg-unmatched"),
    );
  }

  /** The full-size view's values for a card: the choice's where the card has them, else its first. */
  const boxChoice = (card: HTMLElement) => effective(card, choice);

  function show(card: HTMLElement) {
    current = card;
    resetZoom();
    writeLink(card);
    // Only when it changes: the title is a live region, and a switch pressed in the view shows the same screen again.
    const title = card.querySelector(".vg-card-title")?.textContent ?? "";
    if (boxTitle.textContent !== title) boxTitle.textContent = title;
    // The view's switches offer only the values this screen has, so switching never shows nothing.
    const eff = boxChoice(card);
    const own = values(card);
    for (const sw of toArray(box.querySelectorAll<HTMLElement>("[data-vg-dim]"))) {
      const key = sw.getAttribute("data-vg-dim")!;
      showSwitch(sw, eff[key], own[key] ?? []);
    }
    const shown = imageFor(card, eff);
    const shape = shapeOf(eff.size);
    view.setAttribute("data-vg-shape", shape);
    // One screen's worth fits the view whole: a window (a group shown whole), a portrait screen at most 2.4 times as
    // tall as it is wide, or a landscape one at most 0.8 times. A taller full-page capture scrolls. The dialog
    // carries the mark too, so its height is set without :has().
    const tall = Number(shown?.getAttribute("height")) / Number(shown?.getAttribute("width"));
    const whole =
      shown instanceof HTMLImageElement &&
      (card.getAttribute("data-vg-fit") === "contain" || tall <= (shape === "portrait" ? 2.4 : 0.8));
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
      if (i !== -1) {
        // Only the cards either side are planned: a long tab's every card would cost a lot per step.
        const p = panel();
        const effPanel = p ? effective(p, choice) : eff;
        const near = (j: number) =>
          [1, 2, -1, -2].some((by) => (((i + by) % list.length) + list.length) % list.length === j);
        const planned = list.map((c, j) => (near(j) ? planCard(c, effPanel) : {}));
        preloader.jump(
          neighbours(planned, i, theme(), hiDpi()).filter((n) => n.url !== ""),
          false,
        );
      }
    }
  }

  function open(card: HTMLElement) {
    opener = card.querySelector<HTMLElement>("[data-vg-open]");
    show(card);
    if (!box.open) {
      // Locked first, where the page is: opening and focusing the dialog mustn't move it.
      lockPage();
      box.showModal();
      // The dialog itself takes the focus, not its first switch: a browser shows an autofocused button's ring even
      // after a tap. Tab still goes on to the switches, where the ring shows.
      box.focus({ preventScroll: true });
    }
  }

  // The page behind the open view doesn't scroll. A page that had a scrollbar keeps its gutter, so it doesn't shift
  // sideways; a short page gets none.
  let unlock: (() => void) | null = null;
  /** Stops the page behind the open view from scrolling, on every device: overflow: hidden on <html> alone doesn't
   * stop a touch scroll in iOS Safari, so the body is also fixed where it was, and the scroll put back on close. */
  function lockPage() {
    if (unlock) return;
    const html = document.documentElement;
    const body = document.body;
    const x = window.scrollX;
    const y = window.scrollY;
    const before = [html.style.overflow, html.style.getPropertyValue("scrollbar-gutter")];
    const bodyStyle = body.getAttribute("style");
    if (html.scrollHeight > html.clientHeight) html.style.setProperty("scrollbar-gutter", "stable");
    html.style.overflow = "hidden";
    body.style.position = "fixed";
    body.style.top = `${-y}px`;
    body.style.left = "0";
    // No width: with left and right set it fills the page as before, margins and padding included (width: 100% would
    // add the body's padding and reflow the page). Right stops at the scrollbar's gutter, which the page keeps.
    body.style.right = `${html.clientWidth > 0 ? Math.max(0, window.innerWidth - html.clientWidth) : 0}px`;
    unlock = () => {
      html.style.overflow = before[0];
      if (before[1]) html.style.setProperty("scrollbar-gutter", before[1]);
      else html.style.removeProperty("scrollbar-gutter");
      if (bodyStyle === null) body.removeAttribute("style");
      else body.setAttribute("style", bodyStyle);
      // Back to the same place at once, even on a page with smooth scrolling.
      const behavior = html.style.scrollBehavior;
      html.style.scrollBehavior = "auto";
      window.scrollTo(x, y);
      html.style.scrollBehavior = behavior;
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

  // --- Search (the grid's .vg-search-input): every word typed must be in a card's title or caption, ignoring case and
  // accents. Cards that don't match are marked data-vg-unmatched, tabs with none are hidden, and when no tab has any
  // the empty state shows.
  const searchBox = root.querySelector<HTMLInputElement>(".vg-search-input");
  const empty = root.querySelector<HTMLElement>(".vg-empty");
  const emptyText = empty?.textContent ?? "";
  let emptyTimer: ReturnType<typeof setTimeout> | undefined;
  const fold = (text: string) =>
    text
      .toLowerCase()
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "");
  function filter() {
    if (!searchBox) return;
    const words = fold(searchBox.value).split(/\s+/).filter(Boolean);
    let shown: HTMLButtonElement | null = null;
    let first: HTMLButtonElement | null = null;
    let any = false;
    for (const p of all(".vg-panel")) {
      let hits = 0;
      for (const card of toArray(p.querySelectorAll<HTMLElement>(".vg-card"))) {
        const text = fold(
          `${card.querySelector(".vg-card-title")?.textContent ?? ""} ${card.querySelector(".vg-caption")?.textContent ?? ""}`,
        );
        const hit = words.every((w) => text.indexOf(w) !== -1);
        if (hit) card.removeAttribute("data-vg-unmatched");
        else card.setAttribute("data-vg-unmatched", "");
        if (hit && !card.hasAttribute("data-vg-off")) hits++;
      }
      if (hits > 0) any = true;
      const tab = tabs.find((t) => t.getAttribute("aria-controls") === p.id);
      if (!tab) continue;
      tab.hidden = hits === 0 && words.length > 0;
      if (!tab.hidden && !first) first = tab;
      if (!tab.hidden && tab.getAttribute("aria-selected") === "true") shown = tab;
    }
    // The shown tab has no match: the first that has one.
    if (!shown && first) select(first);
    if (empty) {
      const hide = any || words.length === 0;
      // A status that was hidden isn't in the accessibility tree, so showing it alone announces nothing: its words go
      // in a moment after it shows.
      if (!hide && empty.hidden) {
        empty.textContent = "";
        clearTimeout(emptyTimer);
        emptyTimer = setTimeout(() => (empty.textContent = emptyText), 100);
      }
      empty.hidden = hide;
    }
  }
  const onSearch = () => filter();

  // --- New badges (data-vg-new="<days>"): a card whose data-vg-since is within that many days shows its badge. It's
  // decided here, in the reader's browser, so a page built long ago never calls an old screen new.
  const newDays = Number(root.getAttribute("data-vg-new"));
  if (newDays > 0) {
    for (const card of all("[data-vg-since]")) {
      const at = Date.parse(card.getAttribute("data-vg-since") ?? "");
      const badge = card.querySelector<HTMLElement>(".vg-new");
      if (badge) badge.hidden = !(at <= Date.now() && Date.now() - at < newDays * 86_400_000);
    }
  }

  // --- Zoom in the full-size view (on unless data-vg-zoom="off"): ctrl- or cmd-wheel and a trackpad's pinch, a
  // double-click, two fingers on a touch screen, and the + - and 0 keys. No buttons. The image grows in the layout
  // (not a transform), so the view's own scrolling pans it, a finger's included; a mouse drags it. Instant, so there's
  // no motion to reduce. A new screen starts unzoomed.
  const zoomable = root.getAttribute("data-vg-zoom") !== "off";
  const MAX_ZOOM = 8;
  let scale = 1;
  let baseWidth = 0;
  function zoomTo(next: number, x?: number, y?: number) {
    const img = view.querySelector<HTMLImageElement>("img");
    if (!zoomable || !img) return;
    const to = Math.min(Math.max(next, 1), MAX_ZOOM);
    if (to === scale) return;
    const rect = view.getBoundingClientRect();
    // The point under the pointer (or the view's middle) stays where it is.
    const px = x ?? rect.width / 2;
    const py = y ?? rect.height / 2;
    const cx = view.scrollLeft + px;
    const cy = view.scrollTop + py;
    if (scale === 1) baseWidth = img.getBoundingClientRect().width || Number(img.getAttribute("width")) || 0;
    const ratio = to / scale;
    scale = to;
    if (scale === 1) {
      resetZoom();
      return;
    }
    view.setAttribute("data-vg-zoomed", "");
    img.style.width = `${Math.round(baseWidth * scale)}px`;
    view.scrollLeft = cx * ratio - px;
    view.scrollTop = cy * ratio - py;
  }
  function resetZoom() {
    scale = 1;
    view.removeAttribute("data-vg-zoomed");
    view.querySelector<HTMLImageElement>("img")?.style.removeProperty("width");
  }
  /** Zooms to `next` about a point on screen. */
  const zoomAt = (next: number, clientX: number, clientY: number) => {
    const rect = view.getBoundingClientRect();
    zoomTo(next, clientX - rect.left, clientY - rect.top);
  };
  const onWheel = (e: WheelEvent) => {
    // A plain wheel scrolls; with ctrl (a trackpad's pinch sends that) or cmd it zooms.
    if (!(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    // A mouse's notch (about 100) zooms by a quarter; a pinch sends many small steps. Lines and pages count as 20 px.
    const dy = e.deltaMode === 0 ? e.deltaY : e.deltaY * 20;
    zoomAt(scale * Math.exp(-Math.max(-50, Math.min(50, dy)) * 0.005), e.clientX, e.clientY);
  };
  const onDouble = (e: MouseEvent) => {
    if (!(e.target as Element).closest?.("img")) return;
    zoomAt(scale > 1 ? 1 : 2, e.clientX, e.clientY);
  };
  const pointers = new Map<number, { x: number; y: number }>();
  let pinch: { distance: number; scale: number } | null = null;
  let drag: { x: number; y: number; left: number; top: number } | null = null;
  const distance = () => {
    const [a, b] = Array.from(pointers.values());
    return Math.hypot(a.x - b.x, a.y - b.y);
  };
  const onDown = (e: PointerEvent) => {
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (pointers.size === 2) {
      pinch = { distance: distance(), scale };
      drag = null;
    } else if (pointers.size === 1 && e.pointerType === "mouse" && scale > 1 && e.button === 0) {
      drag = { x: e.clientX, y: e.clientY, left: view.scrollLeft, top: view.scrollTop };
      e.preventDefault();
    }
  };
  const onMove = (e: PointerEvent) => {
    if (!pointers.has(e.pointerId)) return;
    pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (pinch && pointers.size === 2 && pinch.distance > 0) {
      const [a, b] = Array.from(pointers.values());
      zoomAt((pinch.scale * distance()) / pinch.distance, (a.x + b.x) / 2, (a.y + b.y) / 2);
    } else if (drag) {
      view.scrollLeft = drag.left - (e.clientX - drag.x);
      view.scrollTop = drag.top - (e.clientY - drag.y);
    }
  };
  const onUp = (e: PointerEvent) => {
    pointers.delete(e.pointerId);
    if (pointers.size < 2) pinch = null;
    if (pointers.size === 0) drag = null;
  };
  /** Zoomed in, the arrow keys pan the image (0 or - goes back to stepping through the screens). */
  function panKey(e: KeyboardEvent): boolean {
    if (e.ctrlKey || e.metaKey || e.altKey) return false;
    const by = Math.round(Math.max(view.clientWidth, view.clientHeight) * 0.1) || 40;
    const move: Record<string, [number, number]> = {
      ArrowLeft: [-by, 0],
      ArrowRight: [by, 0],
      ArrowUp: [0, -by],
      ArrowDown: [0, by],
    };
    const m = move[e.key];
    if (!m) return false;
    view.scrollLeft += m[0];
    view.scrollTop += m[1];
    return true;
  }
  function zoomKey(e: KeyboardEvent): boolean {
    if (!zoomable || e.ctrlKey || e.metaKey || e.altKey) return false;
    if (e.key === "+" || e.key === "=") zoomTo(scale * 1.25);
    else if (e.key === "-" || e.key === "_") zoomTo(scale / 1.25);
    else if (e.key === "0") zoomTo(1);
    else return false;
    return true;
  }

  // --- Deep links (data-vg-links): `#<id>[/<tab>][/<screen>][?<dimension>=<value>&…]` names the shown tab, the open
  // screen and the chosen values. Written with replaceState once the reader changes something, read on load and
  // when the hash changes. Anything it doesn't know is ignored.
  const links = root.hasAttribute("data-vg-links");
  const prefix = boxTitle.id.slice(0, -"-box-title".length);
  let linking = false;
  const tabSlug = (t: HTMLButtonElement) => t.id.slice(`${prefix}-tab-`.length);
  function writeLink(open: HTMLElement | null = box.open ? current : null) {
    if (!links || !linking) return;
    let hash = prefix + (shownVersion !== null && shownVersion !== startVersion ? "@" + shownVersion : "");
    const tab = tabs.find((t) => t.getAttribute("aria-selected") === "true");
    if (tab) hash += "/" + tabSlug(tab);
    const key = open?.getAttribute("data-vg-screen");
    if (key) hash += "/" + encodeURIComponent(key).replace(/%2F/g, "/");
    const query = dims
      .filter((d) => (everything[d.key] ?? []).length > 1 && !(d.key === "theme" && followsPage))
      .map((d) => `${d.key}=${encodeURIComponent(choice[d.key])}`)
      .join("&");
    if (query) hash += "?" + query;
    if (location.hash !== "#" + hash) history.replaceState(history.state, "", "#" + hash);
  }
  /** Shows what the URL's hash names, when it names this gallery. */
  function readLink(scroll: boolean) {
    const decode = (s: string) => {
      try {
        return decodeURIComponent(s);
      } catch {
        return "";
      }
    };
    const [path, query = ""] = location.hash.slice(1).split("?", 2);
    const parts = path.split("/").map(decode);
    const [named, version] = (parts.shift() ?? "").split("@", 2);
    if (named !== prefix) return;
    // Another version first: its gallery reads the link again once it's shown.
    if (shownVersion !== null) {
      const want = version ?? startVersion;
      if (want !== shownVersion && versionOption(want)) {
        showVersion(want, true);
        return;
      }
    }
    const was = linking;
    linking = false;
    for (const pair of query.split("&")) {
      const [key, value] = pair.split("=", 2).map(decode);
      const d = dims.find((x) => x.key === key);
      if (d && value !== undefined && d.values.indexOf(value) !== -1 && !(key === "theme" && followsPage))
        choice[key] = value;
    }
    const tab = tabs.length > 0 ? tabs.find((t) => tabSlug(t) === parts[0]) : undefined;
    if (tab) parts.shift();
    if (tab) select(tab);
    else sync();
    const p = panel();
    const card = p ? cardOf(parts.join("/"), p) : null;
    if (card && !card.hasAttribute("data-vg-off") && canOpen()) open(card);
    else if (box.open) box.close();
    else if (scroll) root.scrollIntoView?.();
    linking = was;
  }
  const onHash = () => readLink(false);

  // --- Versions (.vg-versions): another version's manifest, built with the same options, in place of this gallery.
  const versionSwitch = root.querySelector<HTMLElement>('.vg-versions [data-vg-dim="@version"]');
  const versionOption = (key: string) =>
    versionSwitch
      ? (toArray(versionSwitch.querySelectorAll<HTMLElement>("[data-vg-set]")).find(
          (o) => o.getAttribute("data-vg-set") === key,
        ) ?? null)
      : null;
  const shownVersion = versionSwitch
    ? (toArray(versionSwitch.querySelectorAll<HTMLElement>("[data-vg-set]"))
        .find((o) => o.getAttribute("aria-pressed") === "true" || o.getAttribute("aria-selected") === "true")
        ?.getAttribute("data-vg-set") ?? null)
    : null;
  if (shownVersion !== null && !startVersions.has(root)) startVersions.set(root, shownVersion);
  const startVersion = startVersions.get(root) ?? shownVersion;
  let wanted: string | null = null;
  function showVersion(key: string, fromLink: boolean) {
    const option = versionOption(key);
    const url = option?.getAttribute("data-vg-manifest");
    const json = root.querySelector(".vg-versions")?.getAttribute("data-vg-options");
    if (key === shownVersion) {
      // Back to the version shown while another loads: that one is no longer wanted.
      wanted = null;
      root.removeAttribute("data-vg-loading");
      root.removeAttribute("aria-busy");
      return;
    }
    if (!url || !json) return;
    wanted = key;
    root.setAttribute("data-vg-loading", "");
    root.setAttribute("aria-busy", "true");
    root.removeAttribute("data-vg-version-error");
    let read = manifests.get(url);
    if (!read) {
      read = loadManifest({ manifest: url, fetch: options.fetch });
      manifests.set(url, read);
      // A manifest that couldn't be read is tried again on the next choice.
      read.catch(() => manifests.delete(url));
    }
    read
      .then((manifest) => {
        if (destroyed || wanted !== key) return;
        const html = render(buildModel(manifest, JSON.parse(json) as Options));
        const tab = tabs.find((t) => t.getAttribute("aria-selected") === "true");
        const next: Carry = {
          tab: tab ? tabSlug(tab) : null,
          choice: Object.assign({}, choice),
          search: searchBox?.value ?? "",
          fromLink,
          focus: !!root.querySelector(".vg-versions")?.contains(document.activeElement),
        };
        gallery.destroy();
        const holder = document.createElement("div");
        holder.innerHTML = html;
        const section = holder.querySelector<HTMLElement>("[data-vg]")!;
        for (const a of Array.from(root.attributes)) root.removeAttribute(a.name);
        for (const a of Array.from(section.attributes)) root.setAttribute(a.name, a.value);
        root.replaceChildren();
        for (const n of Array.from(section.childNodes)) root.appendChild(n);
        hydrateWith(root, options, next);
      })
      .catch(() => {
        if (destroyed || wanted !== key) return;
        root.removeAttribute("data-vg-loading");
        root.removeAttribute("aria-busy");
        root.setAttribute("data-vg-version-error", "");
      });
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
      bytes:
        num(img, "data-vg-bytes") ??
        (behind ? estimateBytes(tw, Math.round((height * tw) / width)) : estimateBytes(width, height)),
      fullBytes: use2x
        ? (num(img, "data-vg-2x-bytes") ?? estimateBytes(width * 2, height * 2))
        : (num(img, "data-vg-full-bytes") ?? estimateBytes(width, height)),
    };
  }
  /** A card's images for its tab's values, one per theme it has. */
  function planCard(card: HTMLElement, eff: Choice): PlanCard {
    const out: PlanCard = {};
    const own = values(card).theme ?? [];
    for (const t of everything.theme ?? []) {
      if (own.indexOf(t) === -1) continue;
      const img = imageFor(card, { ...eff, theme: t });
      if (img instanceof HTMLImageElement) out[t] = planImage(img);
    }
    return out;
  }
  /** The cards above the fold: in the viewport now. Other tabs can't be measured while hidden, so they're estimated
   * from the shown one (a portrait card is about half as wide as a landscape one). */
  function planTabs(): { tabs: PlanTab[]; current: number } {
    const panels = tabs.length ? tabs.map(panelOf) : all(".vg-panel");
    const shown = panel();
    const current = Math.max(0, panels.indexOf(shown));
    let fold = 0;
    const shownShape = shown ? shapeOf(effective(shown, choice).size) : "landscape";
    const tabsOut = panels.map((p, i) => {
      if (!p) return { shape: shownShape, cards: [] as PlanCard[] };
      const eff = effective(p, choice);
      const els = toArray(p.querySelectorAll<HTMLElement>(".vg-card")).filter((c) => !isOff(c, eff));
      // Cards whose image failed (replaced by its description) have nothing to load.
      const pairs = els.map((el) => ({ el, card: planCard(el, eff) })).filter((x) => Object.keys(x.card).length > 0);
      if (i === current) {
        fold = pairs.filter(({ el }) => {
          const r = el.getBoundingClientRect();
          return r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth;
        }).length;
      }
      return { shape: shapeOf(eff.size), cards: pairs.map((x) => x.card) };
    });
    const out = tabsOut.map((t, i) => {
      const f =
        i === current || t.shape === shownShape ? fold : t.shape === "portrait" ? fold * 2 : Math.ceil(fold / 2);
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
        theme: theme(),
        themes: everything.theme ?? [],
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
    if (i !== -1 && t.tabs[i]) preloader.hint(tabItems(t.tabs[i], theme(), true));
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
    const option = target.closest<HTMLElement>('[role="option"]');
    if (option && root.contains(option)) {
      choose(option);
      return;
    }
    const b = target.closest<HTMLButtonElement>("button");
    if (!b || !root.contains(b)) return;
    const dim = b.closest("[data-vg-dim]")?.getAttribute("data-vg-dim");
    const value = b.getAttribute("data-vg-set");
    const stepBy = b.getAttribute("data-vg-step");
    const scroll = b.getAttribute("data-vg-scroll");
    if (b.classList.contains("vg-combo-button")) toggleCombo(b);
    else if (dim && value) set(dim, value);
    else if (stepBy) step(Number(stepBy));
    else if (scroll && track) {
      track.scrollBy({ left: Number(scroll) * track.clientWidth * 0.9, behavior: reducedMotion() ? "auto" : "smooth" });
    } else if (b.hasAttribute("data-vg-close")) box.close();
    else if (b.getAttribute("role") === "tab") select(b);
  };
  // --- The combobox (WAI-ARIA APG select-only): a button that opens a listbox of the values. ---
  let openCombo: HTMLElement | null = null;
  let typed = "";
  let typedAt = 0;
  const listOf2 = (button: Element) => button.parentElement!.querySelector<HTMLElement>(".vg-combo-list")!;
  const optionsOf = (button: Element) =>
    toArray(listOf2(button).querySelectorAll<HTMLElement>('[role="option"]')).filter((o) => !o.hidden);
  function activate(button: HTMLElement, option: HTMLElement | undefined) {
    if (!option) return;
    for (const o of optionsOf(button)) o.classList.toggle("vg-active", o === option);
    button.setAttribute("aria-activedescendant", option.id);
    option.scrollIntoView?.({ block: "nearest" });
  }
  const activeOf = (button: Element) => optionsOf(button).find((o) => o.classList.contains("vg-active"));
  function openList(button: HTMLElement, at: "chosen" | "first" | "last" = "chosen") {
    closeCombo();
    const list = listOf2(button);
    list.hidden = false;
    button.setAttribute("aria-expanded", "true");
    openCombo = button;
    const opts = optionsOf(button);
    const chosenOpt = opts.find((o) => o.getAttribute("aria-selected") === "true");
    activate(button, at === "first" ? opts[0] : at === "last" ? opts[opts.length - 1] : (chosenOpt ?? opts[0]));
  }
  function closeCombo() {
    if (!openCombo) return;
    listOf2(openCombo).hidden = true;
    openCombo.setAttribute("aria-expanded", "false");
    openCombo.removeAttribute("aria-activedescendant");
    openCombo = null;
  }
  function toggleCombo(button: HTMLElement) {
    if (openCombo === button) closeCombo();
    else openList(button);
  }
  function choose(option: HTMLElement) {
    const dim = option.closest("[data-vg-dim]")?.getAttribute("data-vg-dim");
    const value = option.getAttribute("data-vg-set");
    const button = option.closest(".vg-combo")?.querySelector<HTMLElement>(".vg-combo-button");
    closeCombo();
    if (dim && value) set(dim, value);
    button?.focus();
  }
  function comboKey(e: KeyboardEvent, button: HTMLElement): boolean {
    const isOpen = openCombo === button;
    const opts = optionsOf(button);
    const active = activeOf(button);
    const i = active ? opts.indexOf(active) : -1;
    if (!isOpen) {
      if (e.key === "Enter" || e.key === " " || e.key === "ArrowDown") openList(button);
      else if (e.key === "ArrowUp") openList(button, "first");
      else if (e.key === "Home") openList(button, "first");
      else if (e.key === "End") openList(button, "last");
      else return false;
      return true;
    }
    if (e.key === "ArrowDown") activate(button, opts[Math.min(i + 1, opts.length - 1)]);
    else if (e.key === "ArrowUp") activate(button, opts[Math.max(i - 1, 0)]);
    else if (e.key === "Home") activate(button, opts[0]);
    else if (e.key === "End") activate(button, opts[opts.length - 1]);
    else if (e.key === "Enter" || e.key === " ") {
      if (active) choose(active);
    } else if (e.key === "Escape") closeCombo();
    else if (e.key === "Tab") {
      if (active) {
        const dim = active.closest("[data-vg-dim]")?.getAttribute("data-vg-dim");
        const value = active.getAttribute("data-vg-set");
        closeCombo();
        if (dim && value) set(dim, value);
      }
      return false;
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      // Typing goes to the next option whose label starts with what was typed (within half a second).
      const now = Date.now();
      typed = now - typedAt > 500 ? e.key.toLowerCase() : typed + e.key.toLowerCase();
      typedAt = now;
      const from = typed.length === 1 ? i + 1 : Math.max(i, 0);
      const order = opts.slice(from).concat(opts.slice(0, from));
      activate(
        button,
        order.find((o) => (o.textContent ?? "").toLowerCase().startsWith(typed)),
      );
    } else return false;
    return true;
  }
  // A <button> clicks on Space's keyup in some browsers, which would toggle the list straight back.
  const onKeyUp = (e: KeyboardEvent) => {
    if (e.key === " " && (e.target as HTMLElement).classList?.contains("vg-combo-button")) e.preventDefault();
  };
  const onOutside = (e: Event) => {
    if (openCombo && !openCombo.parentElement!.contains(e.target as Node)) closeCombo();
  };

  const onKey = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement;
    if (target.classList?.contains("vg-combo-button")) {
      if (comboKey(e, target)) {
        e.preventDefault();
        e.stopPropagation();
      }
      return;
    }
    if (box.open && box.contains(target)) {
      if (scale > 1 && panKey(e)) e.preventDefault();
      else if (e.key === "ArrowRight") step(1);
      else if (e.key === "ArrowLeft") step(-1);
      else if (zoomKey(e)) e.preventDefault();
      return;
    }
    if (target.getAttribute("role") !== "tab") return;
    // Only the tabs the search leaves: a hidden one has nothing to show.
    const shownTabs = tabs.filter((t) => !t.hidden);
    const i = shownTabs.indexOf(target as HTMLButtonElement);
    const next =
      e.key === "ArrowRight"
        ? i + 1
        : e.key === "ArrowLeft"
          ? i - 1
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? shownTabs.length - 1
              : null;
    if (next === null || i === -1) return;
    e.preventDefault();
    select(shownTabs[(next + shownTabs.length) % shownTabs.length], true);
  };
  const onClose = () => {
    closeCombo();
    unlock?.();
    current = null;
    writeLink();
    resetZoom();
    pointers.clear();
    view.replaceChildren();
    if (opener?.isConnected) opener.focus();
    opener = null;
  };

  // A gallery without theme buttons follows the page: <html data-theme> as it changes, else the reader's setting.
  const scheme = matchMedia("(prefers-color-scheme: dark)");
  const onScheme = () => {
    const t = pageChoice();
    const was = linking;
    linking = false;
    if (t) set("theme", t);
    linking = was;
  };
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
  document.addEventListener("pointerdown", onOutside);
  if (caps) {
    root.addEventListener("pointerover", onIntent);
    root.addEventListener("focusin", onIntent);
    // After the page has loaded, in idle time: preloading never competes with the page itself.
    if (document.readyState === "complete") onLoad();
    else addEventListener("load", onLoad, { once: true });
  }
  root.addEventListener("keydown", onKey);
  root.addEventListener("keyup", onKeyUp);
  box.addEventListener("close", onClose);
  track?.addEventListener("scroll", edges, { passive: true });
  searchBox?.addEventListener("input", onSearch);
  if (zoomable) {
    view.addEventListener("wheel", onWheel, { passive: false });
    view.addEventListener("dblclick", onDouble);
    view.addEventListener("pointerdown", onDown);
    view.addEventListener("pointermove", onMove);
    view.addEventListener("pointerup", onUp);
    view.addEventListener("pointercancel", onUp);
  }
  for (const img of all<HTMLImageElement>("img.vg-img")) watch(img);
  // The view scrolls (a full-page capture, a zoomed image), so a keyboard can reach it; and the title, which names the
  // dialog, is read out when previous or next changes it.
  if (!view.hasAttribute("tabindex")) view.tabIndex = 0;
  // Focusable by script only (open() focuses it), and autofocus so the browser's own dialog focusing picks it too.
  box.tabIndex = -1;
  box.setAttribute("autofocus", "");
  boxTitle.setAttribute("aria-live", "polite");

  if (carry) {
    // The version's gallery as the reader left the last one: the same tab, the values it has, the same search.
    for (const d of dims) {
      const v = carry.choice[d.key];
      if (v !== undefined && everything[d.key].indexOf(v) !== -1) choice[d.key] = v;
    }
    const tab = tabs.find((t) => tabSlug(t) === carry.tab);
    if (tab) select(tab);
    if (searchBox && carry.search) {
      searchBox.value = carry.search;
      filter();
    }
  }
  sync();
  edges();
  if (links) {
    if (!carry) readLink(true);
    else if (carry.fromLink) readLink(false);
    addEventListener("hashchange", onHash);
    linking = true;
    if (carry && !carry.fromLink) writeLink();
  }
  if (carry?.focus) {
    root.querySelector<HTMLElement>('.vg-versions .vg-combo-button, .vg-versions [aria-pressed="true"]')?.focus();
  }

  const gallery: Gallery = {
    root,
    set,
    setTheme: (t) => set("theme", t),
    setSize: (s) => set("size", s),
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
      linking = false;
      removeEventListener("hashchange", onHash);
      closeCombo();
      if (box.open) box.close();
      unlock?.();
      root.removeEventListener("click", onClick);
      document.removeEventListener("pointerdown", onOutside);
      root.removeEventListener("pointerover", onIntent);
      root.removeEventListener("focusin", onIntent);
      removeEventListener("load", onLoad);
      destroyed = true;
      clearTimeout(emptyTimer);
      // The markup as it was: the empty state's words (put back on a timer) and no load in progress.
      if (empty) empty.textContent = emptyText;
      root.removeAttribute("data-vg-loading");
      root.removeAttribute("aria-busy");
      preloader?.stop();
      preloader = null;
      root.removeEventListener("keydown", onKey);
      root.removeEventListener("keyup", onKeyUp);
      box.removeEventListener("close", onClose);
      track?.removeEventListener("scroll", edges);
      searchBox?.removeEventListener("input", onSearch);
      view.removeEventListener("wheel", onWheel);
      view.removeEventListener("dblclick", onDouble);
      view.removeEventListener("pointerdown", onDown);
      view.removeEventListener("pointermove", onMove);
      view.removeEventListener("pointerup", onUp);
      view.removeEventListener("pointercancel", onUp);
      observer?.disconnect();
      resize?.disconnect();
      scheme.removeEventListener?.("change", onScheme);
      hydrated.delete(root);
    },
  };
  hydrated.set(root, gallery);
  return gallery;
}
