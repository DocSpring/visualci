// The gallery's HTML from its model: the markup every renderer emits byte for byte (contract/SPEC.md, "The markup"),
// and that hydrate() brings to life. Pure string building, so it runs at build time with no DOM.

import type { Fit, Group, Model, Screen, Size, Theme, Variant } from "./model.js";

/** & < > " ' as entities: the only escaping the contract allows, so every language's output is the same. */
export function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

const SIZE_LABEL: Record<Size, string> = { desktop: "Desktop", phone: "Phone" };

function themeSwitch(): string {
  return (
    '<div class="vg-seg" role="group" aria-label="Theme">' +
    '<button type="button" data-vg-set-theme="light" aria-pressed="false">Light</button>' +
    '<button type="button" data-vg-set-theme="dark" aria-pressed="false">Dark</button>' +
    "</div>"
  );
}

function sizeSwitch(sizes: Size[], extra = ""): string {
  return (
    `<div class="vg-seg${extra}" role="group" aria-label="Screen size">` +
    sizes.map((s) => `<button type="button" data-vg-set-size="${s}" aria-pressed="false">${SIZE_LABEL[s]}</button>`).join("") +
    "</div>"
  );
}

/** The sizes the preloader caps by, where the manifest gives them: of the card's image (`src`), of the full-size one
 * when the card shows a thumbnail, and of the 2x copy. */
function bytesAttrs(v: Variant): string {
  const shown = v.thumb ? v.thumb.bytes : v.bytes;
  return (
    (shown !== null ? ` data-vg-bytes="${shown}"` : "") +
    (v.thumb && v.bytes !== null ? ` data-vg-full-bytes="${v.bytes}"` : "") +
    (v.url2x && v.bytes2x !== null ? ` data-vg-2x-bytes="${v.bytes2x}"` : "")
  );
}

/** An image, shown for `themes`, which its alt text names. */
function image(title: string, v: Variant, themes: Theme[]): string {
  const alt = `${title}, ${SIZE_LABEL[v.size].toLowerCase()}, ${themes.join(" and ")}`;
  return (
    `<img class="vg-img" data-vg-size="${v.size}" data-vg-theme="${themes.join(" ")}" src="${escapeHtml(v.thumb ? v.thumb.url : v.url)}"` +
    (v.thumb ? ` data-src-full="${escapeHtml(v.url)}"` : "") +
    (v.url2x ? ` data-src-2x="${escapeHtml(v.url2x)}"` : "") +
    bytesAttrs(v) +
    ` width="${v.width}" height="${v.height}" alt="${escapeHtml(alt)}" loading="lazy" decoding="async">`
  );
}

/** One card: a link to its first image (which hydrate() turns into the full-size view), every variant at the given
 * sizes, its title and caption. */
function card(sc: Screen, sizes: Size[], heading: string, caption: boolean, fit: Fit): string {
  const imgs: string[] = [];
  const shown: Size[] = [];
  let first: Variant | null = null;
  for (const size of sizes) {
    const at = sc.variants.filter((v) => v.size === size);
    if (at.length === 0) continue;
    shown.push(size);
    first ??= at[0];
    // Every size has both themes (the model refuses a screen without); the same image for both is shown once.
    if (at[0].url === at[1].url && at[0].url2x === at[1].url2x && at[0].thumb?.url === at[1].thumb?.url) {
      imgs.push(image(sc.title, at[0], ["light", "dark"]));
    } else for (const v of at) imgs.push(image(sc.title, v, [v.theme]));
  }
  return (
    `<li class="vg-card" data-vg-screen="${escapeHtml(sc.key)}" data-vg-sizes="${shown.join(" ")}"` +
    (fit === "contain" ? ' data-vg-fit="contain"' : "") +
    ">" +
    `<a class="vg-thumb" href="${escapeHtml(first!.url)}" data-vg-open aria-label="${escapeHtml(sc.title)}: view full size">` +
    imgs.join("") +
    "</a>" +
    `<${heading} class="vg-card-title">${escapeHtml(sc.title)}</${heading}>` +
    (caption && sc.caption !== null ? `<p class="vg-caption">${escapeHtml(sc.caption)}</p>` : "") +
    "</li>"
  );
}

/** Preloading with the defaults needs no attribute; off, or with caps of the site's own, says so. */
function preloadAttr(p: Model["preload"]): string {
  if (p === null) return "";
  if (p === "off") return ' data-vg-preload="off"';
  return ` data-vg-preload="fold=${p.fold} count=${p.count} bytes=${p.bytes} parallel=${p.parallel}"`;
}

/** The gallery's markup: one line per block, no indentation, "\n" after each line. */
export function render(model: Model): string {
  const id = escapeHtml(model.id);
  const h = (offset: number) => `h${Math.min(model.headingLevel + offset, 6)}`;
  const below = model.title === null ? 0 : 1;
  const out: string[] = [];

  // The size shown before the script runs: the first panel's (only it shows without the script).
  const size = model.layout === "strip" ? stripSize(model) : model.groups[0].sizes[0];
  out.push(
    `<section class="vg" data-vg data-vg-layout="${model.layout}" aria-label="${escapeHtml(model.label)}" data-vg-size="${size}"` +
      (model.themeSwitch ? "" : ' data-vg-theme-source="page"') +
      preloadAttr(model.preload) +
      ">",
  );
  if (model.title !== null) out.push(`<${h(0)} class="vg-title">${escapeHtml(model.title)}</${h(0)}>`);
  if (model.layout === "strip") strip(model, id, h(below), out);
  else grid(model, id, h(below), h(below + 1), out);

  if (model.seeAll) {
    out.push(`<p class="vg-see-all"><a href="${escapeHtml(model.seeAll.href)}">${escapeHtml(model.seeAll.text)}</a></p>`);
  }
  if (model.credit) {
    out.push('<p class="vg-credit">Screenshots by <a href="https://visualci.com">VisualCI</a></p>');
  }
  out.push(`<dialog class="vg-box" aria-labelledby="${id}-box-title">`);
  out.push(
    `<div class="vg-box-bar"><${h(below)} class="vg-box-title" id="${id}-box-title"></${h(below)}>` +
      '<div class="vg-controls">' +
      (model.themeSwitch ? themeSwitch() : "") +
      (model.layout === "grid" ? sizeSwitch(["desktop", "phone"], " vg-box-sizes") : "") +
      '<button type="button" class="vg-icon" data-vg-step="-1" aria-label="Previous screen">‹</button>' +
      '<button type="button" class="vg-icon" data-vg-step="1" aria-label="Next screen">›</button>' +
      "</div>" +
      '<button type="button" class="vg-icon" data-vg-close aria-label="Close">×</button>' +
      "</div>",
  );
  out.push('<div class="vg-box-view"></div>');
  out.push("</dialog>");
  out.push("</section>");
  return out.join("\n") + "\n";
}

function grid(model: Model, id: string, gh: string, ch: string, out: string[]) {
  const tabs = model.groups.length > 1;
  if (tabs) {
    out.push(`<div class="vg-tabs" role="tablist" aria-label="${escapeHtml(model.label)}">`);
    model.groups.forEach((g, i) => {
      out.push(
        `<button type="button" role="tab" id="${id}-tab-${g.slug}" aria-controls="${id}-panel-${g.slug}"` +
          ` aria-selected="${i === 0}" tabindex="${i === 0 ? 0 : -1}">${escapeHtml(g.name)}</button>`,
      );
    });
    out.push("</div>");
  }
  model.groups.forEach((g, i) => {
    out.push(
      `<div class="vg-panel" id="${id}-panel-${g.slug}" data-vg-sizes="${g.sizes.join(" ")}"` +
        (tabs ? ` role="tabpanel" aria-labelledby="${id}-tab-${g.slug}"` : "") +
        (i > 0 ? " hidden" : "") +
        ">",
    );
    const controls = (model.themeSwitch ? themeSwitch() : "") + (g.sizes.length > 1 ? sizeSwitch(g.sizes) : "");
    out.push(
      `<div class="vg-bar"><${gh} class="vg-group-title">${escapeHtml(g.title)}</${gh}>` +
        (controls ? `<div class="vg-controls">${controls}</div>` : "") +
        "</div>",
    );
    out.push('<ul class="vg-grid">');
    for (const sc of g.screens) out.push(card(sc, g.sizes, ch, true, g.fit));
    out.push("</ul>");
    out.push("</div>");
  });
}

/** Every screen of every group at one size (desktop when any group has it) in one row. */
function stripSize(model: Model): Size {
  return model.groups.some((g: Group) => g.sizes.includes("desktop")) ? "desktop" : "phone";
}

function strip(model: Model, id: string, ch: string, out: string[]) {
  const size = stripSize(model);
  out.push(`<div class="vg-panel" id="${id}-strip" data-vg-sizes="${size}">`);
  out.push(
    '<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="Scroll back">‹</button>',
  );
  out.push('<ul class="vg-grid vg-track">');
  for (const g of model.groups) {
    for (const sc of g.screens) if (sc.variants.some((v) => v.size === size)) out.push(card(sc, [size], ch, false, g.fit));
  }
  out.push("</ul>");
  out.push(
    '<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="Scroll forward">›</button></div>',
  );
  out.push("</div>");
}
