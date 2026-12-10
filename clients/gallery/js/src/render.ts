// The gallery's HTML from its model: the markup every renderer emits byte for byte (contract/SPEC.md, "The markup"),
// and that hydrate() brings to life. Pure string building, so it runs at build time with no DOM.

import type { Dimension, Fit, Group, Model, Screen, Variant } from "./model.js";
import { DEVICES, TRANSITION_DEFAULTS, TRANSITION_MS } from "./model.js";

/** & < > " ' as entities: the only escaping the contract allows, so every language's output is the same. */
export function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/** One of the gallery's words (Text), escaped, with every `{name}` in it replaced by `html`. */
/** The section's transition per device, as "mobile tablet desktop" lists, when it isn't the default. */
function transitionAttrs(model: Model): string {
  const usual = DEVICES.every(
    (d) =>
      model.transition[d] === TRANSITION_DEFAULTS[d] &&
      model.transitionDuration[d] === TRANSITION_MS[model.transition[d]],
  );
  if (usual) return "";
  const kinds = DEVICES.map((d) => model.transition[d]).join(" ");
  const ms = DEVICES.map((d) => model.transitionDuration[d]).join(" ");
  return ` data-vg-transition="${kinds}" data-vg-transition-ms="${ms}"`;
}

function fill(text: string, name: string, html: string): string {
  return escapeHtml(text).split(name).join(html);
}

type Choice = Record<string, string>;

/** A dimension's switch: segmented buttons for two or three values, a select-only combobox for more. */
function dimSwitch(d: Dimension, keys: string[], place: string, current: string, id: string): string {
  const label = (k: string) => escapeHtml(d.values.find((v) => v.key === k)!.label);
  const name = escapeHtml(d.label);
  if (keys.length <= 3) {
    return (
      `<div class="vg-seg" role="group" aria-label="${name}" data-vg-dim="${d.key}">` +
      keys.map((k) => `<button type="button" data-vg-set="${k}" aria-pressed="false">${label(k)}</button>`).join("") +
      "</div>"
    );
  }
  // "--" can't occur in a slug or a key, so these ids never meet another.
  const list = `${id}-${place}--${d.key}`;
  return (
    `<div class="vg-combo" data-vg-dim="${d.key}">` +
    `<button type="button" class="vg-combo-button" role="combobox" aria-label="${name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="${list}">${label(current)}</button>` +
    `<ul class="vg-combo-list" role="listbox" id="${list}" aria-label="${name}" hidden>` +
    keys
      .map((k) => `<li role="option" id="${list}--${k}" data-vg-set="${k}" aria-selected="false">${label(k)}</li>`)
      .join("") +
    "</ul></div>"
  );
}

/** The Version switch: Latest, then each reported version, the one shown chosen in the markup. */
function versionSwitch(model: Model, id: string): string {
  const v = model.versions!;
  const all = [{ key: "latest", label: model.text.latest, manifest: v.latest }].concat(v.list);
  const name = escapeHtml(model.text.version);
  const attrs = (x: { key: string; manifest: string }) =>
    `data-vg-set="${x.key}" data-vg-manifest="${escapeHtml(x.manifest)}"`;
  if (all.length <= 3) {
    return (
      `<div class="vg-seg" role="group" aria-label="${name}" data-vg-dim="@version">` +
      all
        .map(
          (x) =>
            `<button type="button" ${attrs(x)} aria-pressed="${x.key === v.current}">${escapeHtml(x.label)}</button>`,
        )
        .join("") +
      "</div>"
    );
  }
  const list = `${id}-version`;
  const current = all.find((x) => x.key === v.current)!;
  return (
    '<div class="vg-combo" data-vg-dim="@version">' +
    `<button type="button" class="vg-combo-button" role="combobox" aria-label="${name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="${list}">${escapeHtml(current.label)}</button>` +
    `<ul class="vg-combo-list" role="listbox" id="${list}" aria-label="${name}" hidden>` +
    all
      .map(
        (x) =>
          `<li role="option" id="${list}--${x.key}" ${attrs(x)} aria-selected="${x.key === v.current}">${escapeHtml(x.label)}</li>`,
      )
      .join("") +
    "</ul></div>"
  );
}

/** A switch for each dimension with two or more of `values` (not the theme's without its switch). */
function switches(model: Model, values: Record<string, string[]>, place: string, current: Choice, id: string): string {
  return model.dimensions
    .filter((d) => values[d.key].length > 1 && (d.key !== "theme" || model.themeSwitch))
    .map((d) => dimSwitch(d, values[d.key], place, current[d.key], id))
    .join("");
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

/** What shows until the image loads (hydrate.ts paints it): its average colour and its ThumbHash. Attributes, not
 * a style, so a strict style-src still allows the gallery. Both are checked when the model is built: a colour is
 * #rrggbb and a ThumbHash base64, neither needing escaping. */
function placeholderAttrs(v: Variant): string {
  return (v.color ? ` data-vg-color="${v.color}"` : "") + (v.thumbhash ? ` data-vg-thumbhash="${v.thumbhash}"` : "");
}

const comboOf = (model: Model, values: Choice) => model.dimensions.map((d) => values[d.key]).join(".");

/** A card's combination for a choice: its own first value of each dimension (but a "hide" one, where the card is
 * off) it lacks the chosen one of. A strip's card can lack an "error" dimension's value its group doesn't have. */
function cardCombo(model: Model, sc: Screen, choice: Choice): Choice {
  const out: Choice = {};
  for (const d of model.dimensions) {
    const has = sc.variants.some((v) => v.values[d.key] === choice[d.key]);
    out[d.key] = !has && d.missing !== "hide" ? sc.variants[0].values[d.key] : choice[d.key];
  }
  // The card's first value must also go with the rest of the combination: take it from a variant that has the rest.
  for (const d of model.dimensions) {
    if (d.missing === "hide" || sc.variants.some((v) => v.values[d.key] === choice[d.key])) continue;
    const match = sc.variants.find((v) =>
      model.dimensions.every((e) => e.key === d.key || v.values[e.key] === out[e.key]),
    );
    if (match) out[d.key] = match.values[d.key];
  }
  return out;
}

/** Off for a choice: some "hide" dimension's chosen value isn't among the card's. */
function cardOff(model: Model, sc: Screen, choice: Choice): boolean {
  return model.dimensions.some(
    (d) => d.missing === "hide" && !sc.variants.some((v) => v.values[d.key] === choice[d.key]),
  );
}

interface Img {
  variants: Variant[];
}

/** One card: a link to its image for the choice (which hydrate() turns into the full-size view), the images, its
 * title and caption. */
function card(
  model: Model,
  g: Group,
  sc: Screen,
  choice: Choice,
  variants: Variant[],
  heading: string,
  caption: boolean,
  fit: Fit,
  narrow: Choice | null = null,
): string {
  const imgs: Img[] = [];
  for (const v of variants) {
    const same = imgs.find(
      (i) =>
        i.variants[0].url === v.url && i.variants[0].url2x === v.url2x && i.variants[0].thumb?.url === v.thumb?.url,
    );
    if (same) same.variants.push(v);
    else imgs.push({ variants: [v] });
  }
  const combo = cardCombo(model, sc, choice);
  const holds = (i: Img, c: Choice) => i.variants.some((v) => comboOf(model, v.values) === comboOf(model, c));
  const first = imgs.find((i) => holds(i, combo)) ?? imgs[0];
  const themes = g.values.theme;
  const follows = themes.includes("light") && themes.includes("dark");
  const marksFor = (c: Choice) => {
    const at = cardCombo(model, sc, c);
    return (i: Img): string | null => {
      if (!follows) return holds(i, at) ? "" : null;
      const marks = ["light", "dark"].filter((t) => holds(i, cardCombo(model, sc, { ...c, theme: t })));
      return marks.length > 0 ? marks.join(" ") : null;
    };
  };
  const shown = marksFor(choice);
  const narrowShown = narrow ? marksFor(narrow) : () => null;
  return (
    `<li class="vg-card" data-vg-screen="${escapeHtml(sc.key)}"` +
    (cardOff(model, sc, choice) ? " data-vg-off" : "") +
    (narrow && cardOff(model, sc, narrow) ? " data-vg-narrow-off" : "") +
    (fit === "contain" ? ' data-vg-fit="contain"' : "") +
    (model.newBadges !== null && sc.since !== null ? ` data-vg-since="${escapeHtml(sc.since)}"` : "") +
    ">" +
    `<a class="vg-thumb" href="${escapeHtml(first.variants[0].url)}" data-vg-open aria-label="${fill(model.text.open, "{title}", escapeHtml(sc.title))}">` +
    imgs.map((i) => image(model, g, sc.title, i, shown(i), narrowShown(i))).join("") +
    "</a>" +
    (model.newBadges !== null && sc.since !== null
      ? sc.change !== null
        ? `<a class="vg-new" href="${escapeHtml(sc.change)}" aria-label="${fill(model.text.change, "{title}", escapeHtml(sc.title))}" hidden>${escapeHtml(model.text.new)}</a>`
        : `<span class="vg-new" hidden>${escapeHtml(model.text.new)}</span>`
      : "") +
    `<${heading} class="vg-card-title">${escapeHtml(sc.title)}</${heading}>` +
    (caption && sc.caption !== null ? `<p class="vg-caption">${escapeHtml(sc.caption)}</p>` : "") +
    "</li>"
  );
}

/** An image, for the combinations its variants are; its alt text names the values that differ within the group. */
function image(model: Model, g: Group, title: string, i: Img, shown: string | null, narrow: string | null): string {
  const v = i.variants[0];
  const parts = [title];
  for (const d of model.dimensions) {
    if (g.values[d.key].length < 2) continue;
    parts.push(
      d.values
        .filter((x) => i.variants.some((w) => w.values[d.key] === x.key))
        .map((x) => x.label)
        .join(model.text.and),
    );
  }
  return (
    `<img class="vg-img" data-vg-for="${i.variants.map((w) => comboOf(model, w.values)).join(" ")}"` +
    (shown !== null ? ` data-vg-shown="${shown}"` : "") +
    (narrow !== null ? ` data-vg-narrow="${narrow}"` : "") +
    ` src="${escapeHtml(v.thumb ? v.thumb.url : v.url)}"` +
    (v.thumb ? ` data-src-full="${escapeHtml(v.url)}"` : "") +
    (v.url2x ? ` data-src-2x="${escapeHtml(v.url2x)}"` : "") +
    bytesAttrs(v) +
    placeholderAttrs(v) +
    ` width="${v.width}" height="${v.height}" alt="${escapeHtml(parts.join(", "))}" loading="lazy" decoding="async">`
  );
}

/** Preloading with the defaults needs no attribute; off, or with caps of the site's own, says so. */
function preloadAttr(p: Model["preload"]): string {
  if (p === null) return "";
  if (p === "off") return ' data-vg-preload="off"';
  return ` data-vg-preload="fold=${p.fold} count=${p.count} bytes=${p.bytes} parallel=${p.parallel}"`;
}

/** The starting choice: the first group's first value of each dimension (the grid), or the first value any group
 * has (the strip). */
function startChoice(model: Model): Choice {
  const out: Choice = {};
  for (const d of model.dimensions) {
    out[d.key] =
      model.layout === "strip"
        ? d.values.find((v) => model.groups.some((g) => g.values[d.key].includes(v.key)))!.key
        : model.groups[0].values[d.key][0];
  }
  return out;
}

/** A group's start: the choice's value of each dimension when the group has it, else the group's first. */
function groupChoice(model: Model, g: Group, choice: Choice): Choice {
  const out: Choice = {};
  for (const d of model.dimensions)
    out[d.key] = g.values[d.key].includes(choice[d.key]) ? choice[d.key] : g.values[d.key][0];
  return out;
}

/** The size a narrow screen starts on: the last portrait size (sizes go from the widest down), if any. */
function narrowSize(model: Model): string | null {
  const sizes = model.dimensions.find((d) => d.key === "size")!.values.filter((v) => v.shape === "portrait");
  return sizes.length > 0 ? sizes[sizes.length - 1].key : null;
}

const shapeOf = (model: Model, size: string) =>
  model.dimensions.find((d) => d.key === "size")!.values.find((v) => v.key === size)!.shape ?? "landscape";

/** The gallery's markup: one line per block, no indentation, "\n" after each line. */
export function render(model: Model): string {
  const id = escapeHtml(model.id);
  const h = (offset: number) => `h${Math.min(model.headingLevel + offset, 6)}`;
  const below = model.title === null ? 0 : 1;
  const out: string[] = [];
  const choice = startChoice(model);
  const dims = model.dimensions.map((d) => `${d.key}:${d.missing}:${d.values.map((v) => v.key).join(",")}`).join(" ");
  const portrait = model.dimensions
    .find((d) => d.key === "size")!
    .values.filter((v) => v.shape === "portrait")
    .map((v) => v.key)
    .join(" ");

  out.push(
    `<section class="vg" data-vg data-vg-layout="${model.layout}" aria-label="${escapeHtml(model.label)}" data-vg-dims="${dims}"` +
      (portrait ? ` data-vg-portrait="${portrait}"` : "") +
      (model.themeSwitch ? "" : ' data-vg-theme-source="page"') +
      preloadAttr(model.preload) +
      (model.deepLinks ? " data-vg-links" : "") +
      (model.zoom ? "" : ' data-vg-zoom="off"') +
      (model.wrap ? "" : ' data-vg-wrap="off"') +
      transitionAttrs(model) +
      (model.newBadges !== null ? ` data-vg-new="${model.newBadges}"` : "") +
      ">",
  );
  if (model.title !== null) out.push(`<${h(0)} class="vg-title">${escapeHtml(model.title)}</${h(0)}>`);
  if (model.versions) {
    out.push(
      `<div class="vg-versions" data-vg-options="${escapeHtml(model.versions.options)}">${versionSwitch(model, id)}</div>`,
    );
  }
  if (model.search) {
    const words = escapeHtml(model.text.search);
    out.push(
      `<div class="vg-search"><input type="search" class="vg-search-input" id="${id}-search" aria-label="${words}" placeholder="${words}" autocomplete="off"></div>`,
    );
  }
  if (model.layout === "strip") strip(model, id, choice, h(below), out);
  else grid(model, id, choice, h(below), h(below + 1), out);

  if (model.seeAll) {
    out.push(
      `<p class="vg-see-all"><a href="${escapeHtml(model.seeAll.href)}">${escapeHtml(model.seeAll.text)}</a></p>`,
    );
  }
  if (model.credit) {
    const link = '<a href="https://visualci.com">VisualCI</a>';
    out.push(`<p class="vg-credit">${fill(model.text.credit, "{link}", link)}</p>`);
  }
  let boxSwitches = "";
  if (model.layout === "grid") {
    const all: Record<string, string[]> = {};
    const firsts: Choice = {};
    for (const d of model.dimensions) {
      all[d.key] = d.values.map((v) => v.key).filter((k) => model.groups.some((g) => g.values[d.key].includes(k)));
      firsts[d.key] = all[d.key][0];
    }
    boxSwitches = switches(model, all, "box", firsts, id);
  }
  out.push(`<dialog class="vg-box" aria-labelledby="${id}-box-title">`);
  out.push(
    `<div class="vg-box-bar"><${h(below)} class="vg-box-title" id="${id}-box-title"></${h(below)}>` +
      '<div class="vg-controls">' +
      boxSwitches +
      `<button type="button" class="vg-icon" data-vg-step="-1" aria-label="${escapeHtml(model.text.previous)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>` +
      `<button type="button" class="vg-icon" data-vg-step="1" aria-label="${escapeHtml(model.text.next)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button>` +
      "</div>" +
      `<button type="button" class="vg-icon" data-vg-close aria-label="${escapeHtml(model.text.close)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M6 6l12 12M18 6 6 18"/></svg></button>` +
      "</div>",
  );
  out.push('<div class="vg-box-view"></div>');
  out.push("</dialog>");
  out.push("</section>");
  return out.join("\n") + "\n";
}

function grid(model: Model, id: string, choice: Choice, gh: string, ch: string, out: string[]) {
  const tabs = model.groups.length > 1;
  if (tabs) {
    out.push(`<div class="vg-tabs" role="tablist" aria-label="${escapeHtml(model.label)}">`);
    for (const g of model.groups) {
      const on = g.slug === model.group;
      const ids =
        ` id="${id}-tab-${g.slug}" aria-controls="${id}-panel-${g.slug}"` +
        ` aria-selected="${on}" tabindex="${on ? 0 : -1}"`;
      out.push(
        model.tabPaths === null
          ? `<button type="button" role="tab"${ids}>${escapeHtml(g.name)}</button>`
          : `<a role="tab" href="${escapeHtml(model.tabPaths)}/${g.slug}"${ids}` +
              (g.pageTitle === null ? "" : ` data-vg-page-title="${escapeHtml(g.pageTitle)}"`) +
              (g.description === null ? "" : ` data-vg-page-description="${escapeHtml(g.description)}"`) +
              `>${escapeHtml(g.name)}</a>`,
      );
    }
    out.push("</div>");
  }
  const small = narrowSize(model);
  model.groups.forEach((g) => {
    const start = groupChoice(model, g, choice);
    const narrow =
      small !== null && g.values.size.includes(small) && start.size !== small ? { ...start, size: small } : null;
    out.push(
      `<div class="vg-panel" id="${id}-panel-${g.slug}" data-vg-shape="${shapeOf(model, start.size)}"` +
        (narrow ? " data-vg-narrow" : "") +
        (tabs ? ` role="tabpanel" aria-labelledby="${id}-tab-${g.slug}"` : "") +
        (g.slug !== model.group ? " hidden" : "") +
        ">",
    );
    const controls = switches(model, g.values, `panel-${g.slug}`, start, id);
    out.push(
      `<div class="vg-bar"><${gh} class="vg-group-title">${escapeHtml(g.title)}</${gh}>` +
        (controls ? `<div class="vg-controls">${controls}</div>` : "") +
        "</div>",
    );
    out.push('<ul class="vg-grid">');
    for (const sc of g.screens) out.push(card(model, g, sc, start, sc.variants, ch, true, g.fit, narrow));
    out.push("</ul>");
    out.push("</div>");
  });
  if (model.search) out.push(`<p class="vg-empty" role="status" hidden>${escapeHtml(model.text.empty)}</p>`);
}

function strip(model: Model, id: string, choice: Choice, ch: string, out: string[]) {
  out.push(`<div class="vg-panel" id="${id}-strip" data-vg-shape="${shapeOf(model, choice.size)}">`);
  out.push(
    `<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="${escapeHtml(model.text.back)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>`,
  );
  out.push('<ul class="vg-grid vg-track">');
  for (const g of model.groups) {
    for (const sc of g.screens) {
      if (cardOff(model, sc, choice)) continue;
      const combo = cardCombo(model, sc, choice);
      const variants = sc.variants.filter((v) =>
        model.dimensions.every((d) => d.key === "theme" || v.values[d.key] === combo[d.key]),
      );
      out.push(card(model, g, sc, choice, variants, ch, false, g.fit));
    }
  }
  out.push("</ul>");
  out.push(
    `<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="${escapeHtml(model.text.forward)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button></div>`,
  );
  out.push("</div>");
}
