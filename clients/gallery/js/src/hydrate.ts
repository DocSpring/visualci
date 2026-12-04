// Brings the contract's markup to life (contract/SPEC.md, "Behaviour"): one theme and one size for the whole gallery
// and its full-size view, tabs, the strip's scroll buttons, and the full-size view itself, a native <dialog> with
// previous and next. It reads only the markup, so it works the same on HTML a server rendered and on HTML mount()
// rendered. Without <dialog> (Safari before 15.4) each card stays a link to its image.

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
    span.setAttribute("data-size", img.getAttribute("data-size") ?? "");
    span.setAttribute("data-theme", img.getAttribute("data-theme") ?? "");
    span.textContent = img.alt;
    img.replaceWith(span);
  };
  if (img.complete && img.getAttribute("src") && img.naturalWidth === 0) fail();
  else img.addEventListener("error", fail, { once: true });
}

const listOf = (value: string | null | undefined) => (value ?? "").split(" ").filter(Boolean);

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
  const all = (selector: string) => Array.prototype.slice.call(root.querySelectorAll(selector)) as HTMLElement[];
  const tabs = all('[role="tab"]') as HTMLButtonElement[];
  const track = root.querySelector<HTMLElement>(".vg-track");
  const followsPage = root.getAttribute("data-vg-theme-source") === "page";
  let current: HTMLElement | null = null;
  let opener: HTMLElement | null = null;

  const panel = () => root.querySelector<HTMLElement>(".vg-panel:not([hidden])");
  const panelOf = (t: HTMLButtonElement) => all(".vg-panel").find((p) => p.id === t.getAttribute("aria-controls")) ?? null;
  const cardOf = (key: string, within: HTMLElement) =>
    (Array.prototype.slice.call(within.querySelectorAll("[data-vg-screen]")) as HTMLElement[]).find(
      (c) => c.getAttribute("data-vg-screen") === key,
    ) ?? null;
  /** The card's image for the gallery's theme and size. */
  const shownIn = (card: HTMLElement) =>
    card.querySelector<HTMLElement>(
      `.vg-img[data-size="${root.getAttribute("data-size")}"][data-theme~="${root.getAttribute("data-theme")}"]`,
    );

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
    root.setAttribute(`data-${key}`, value);
    for (const b of all(`[data-vg-${key}]`)) {
      b.setAttribute("aria-pressed", String(b.getAttribute(`data-vg-${key}`) === value));
    }
    sync();
  }

  // The size the reader chose (phone to begin with on a narrow screen). A tab without it shows the size it has,
  // without changing the choice, so the next tab is back at the chosen size.
  let chosen: Size = matchMedia("(max-width: 47.99rem)").matches ? "phone" : "desktop";
  function fit() {
    const sizes = listOf(panel()?.getAttribute("data-sizes")) as Size[];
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

  function cards(): HTMLElement[] {
    const size = root.getAttribute("data-size") ?? "";
    return all(".vg-panel:not([hidden]) .vg-card").filter((c) => listOf(c.getAttribute("data-sizes")).indexOf(size) !== -1);
  }

  function show(card: HTMLElement) {
    current = card;
    boxTitle.textContent = card.querySelector(".vg-card-title")?.textContent ?? "";
    const sizes = listOf(card.closest(".vg-panel")?.getAttribute("data-sizes"));
    const boxSizes = box.querySelector<HTMLElement>(".vg-box-sizes");
    if (boxSizes) {
      boxSizes.hidden = sizes.length < 2;
      for (const b of Array.prototype.slice.call(boxSizes.querySelectorAll("[data-vg-size]")) as HTMLElement[]) {
        b.hidden = sizes.indexOf(b.getAttribute("data-vg-size") ?? "") === -1;
      }
    }
    const shown = shownIn(card);
    view.setAttribute("data-size", root.getAttribute("data-size") ?? "");
    // A new element each time: reusing one keeps the previous picture on screen until the new one loads.
    view.replaceChildren();
    if (shown instanceof HTMLImageElement) {
      const big = document.createElement("img");
      const src = shown.getAttribute("src") ?? "";
      big.alt = shown.alt;
      big.width = shown.width;
      big.height = shown.height;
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
    opener = card.querySelector<HTMLElement>("[data-vg-open]");
    show(card);
    if (!box.open) box.showModal();
  }

  function step(by: number) {
    const list = cards();
    if (!current || list.length === 0) return;
    const i = list.indexOf(current);
    show(list[(Math.max(i, 0) + by + list.length) % list.length]);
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
    const theme = b.getAttribute("data-vg-theme");
    const size = b.getAttribute("data-vg-size") as Size | null;
    const stepBy = b.getAttribute("data-vg-step");
    const scroll = b.getAttribute("data-vg-scroll");
    if (theme) set("theme", theme);
    else if (size) {
      chosen = size;
      set("size", size);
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

  root.addEventListener("click", onClick);
  root.addEventListener("keydown", onKey);
  box.addEventListener("close", onClose);
  track?.addEventListener("scroll", edges, { passive: true });
  for (const img of all("img.vg-img") as HTMLImageElement[]) watch(img);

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
      root.removeEventListener("click", onClick);
      root.removeEventListener("keydown", onKey);
      box.removeEventListener("close", onClose);
      track?.removeEventListener("scroll", edges);
      observer?.disconnect();
      scheme.removeEventListener?.("change", onScheme);
      hydrated.delete(root);
    },
  };
  hydrated.set(root, gallery);
  return gallery;
}
