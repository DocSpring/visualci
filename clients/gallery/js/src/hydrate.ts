// Brings the contract's markup to life (contract/SPEC.md, "Behaviour"): one theme and one size for the whole gallery
// and its full-size view, tabs, the strip's scroll buttons, and the full-size view itself, a native <dialog> with
// previous and next. It reads only the markup, so it works the same on HTML a server rendered and on HTML mount()
// rendered. Without <dialog> (Safari before 15.4) each card stays a link to its image.
//
// Every attribute it reads or sets starts with data-vg-, so a site's own [data-theme] rules never reach the gallery.

import type { Size, Theme } from "./model.js";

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

const hydrated = new WeakMap<HTMLElement, Gallery>();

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
export function hydrate(el: HTMLElement): Gallery {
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
      const src = shownIn(card)?.getAttribute("src");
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
  }

  // The size the reader chose (phone to begin with on a narrow screen). A tab without it shows the size it has,
  // without changing the choice, so the next tab is back at the chosen size.
  let chosen: Size = matchMedia("(max-width: 47.99rem)").matches ? "phone" : "desktop";
  function fit() {
    const sizes = sizesOf(panel());
    set("size", sizes.length === 0 || sizes.indexOf(chosen) !== -1 ? chosen : sizes[0]);
  }

  function select(tab: HTMLButtonElement, focus = false) {
    for (const t of tabs) {
      const on = t === tab;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      const p = panelOf(t);
      if (p) p.hidden = !on;
    }
    if (focus) tab.focus();
    fit();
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
      const src = shown.getAttribute("src") ?? "";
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
