// One screenshot from the gallery's manifest, for a page or a README: an <img>, or a <picture> that shows the dark
// shot when the reader's setting is dark (contract/SPEC.md, "A single screenshot"). Pure string building, like
// render.ts.

import {
  buildModel,
  checkManifest,
  dimensionsOption,
  parseShot,
  type GroupOptions,
  type Manifest,
  type ManifestGroup,
  type ManifestItem,
  type Variant,
} from "./model.js";
import { escapeHtml } from "./render.js";

export interface ScreenshotOptions {
  /** The screen's key, as the gallery's `screens` and `order` name it (`overview`, `ios/sessions`). */
  screen: string;
  /** The group it's in. Default: the first group that has the screen. */
  group?: string | null;
  /** The theme value to show. Default: the screen's first, with its dark shot for readers whose setting is dark. */
  theme?: string | null;
  /** The size value to show. Default: the screen's first that has the theme. */
  size?: string | null;
  /** The image's alt text. Default: the screen's title, made from its key. */
  alt?: string | null;
  /** Link the image to its full-size original. Default false. */
  link?: boolean | null;
  /** Show the manifest's small copy where it has one. Default false. */
  thumb?: boolean | null;
  /** "lazy" (the default) or "eager". */
  loading?: "lazy" | "eager" | null;
  /** As the gallery's options of the same names, so a screen's shots pair the same way. */
  dimensions?: unknown;
  groups?: Record<string, GroupOptions> | null;
}

/** The image a screenshot shows: its URL, its 2x copy's, and its size in CSS pixels. */
interface Picked {
  src: string;
  src2x: string | null;
  width: number;
  height: number;
}

interface Shown {
  light: Picked;
  dark: Picked | null;
  href: string;
  link: boolean;
  alt: string;
  loading: string;
}

function fail(message: string): never {
  throw new Error(message);
}

const given = (v: unknown) => v !== undefined && v !== null;

function check(options: unknown, key: string, ok: (v: unknown) => boolean): void {
  const v = (options as Record<string, unknown>)[key];
  if (given(v) && !ok(v)) fail(`screenshot option ${key} is invalid`);
}

/** The screen's items in its group. When every one is a 2x shot, a 1x copy of each comes after them, so the screen
 * still has images: its 2x shots at half their size. Otherwise the screen is the gallery's, 2x shots only as 2x copies. */
function screenItems(group: ManifestGroup, screen: string, dims: ReturnType<typeof dimensionsOption>): ManifestItem[] {
  const items = group.items.filter((item) => parseShot(item.name, dims).key === screen);
  if (!items.every((item) => parseShot(item.name, dims).x2)) return items;
  const halves = items.map((item) => {
    const width = Math.floor((item.width + 1) / 2);
    const height = Math.floor((2 * item.height * width + item.width) / (2 * item.width));
    const name = item.name.replace(/\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])$/, "").replace(/-2x$/, "");
    return { name, url: item.url, width, height, thumb: item.thumb };
  });
  return items.concat(halves);
}

function pick(v: Variant, thumb: boolean): Picked {
  if (thumb && v.thumb) return { src: v.thumb.url, src2x: null, width: v.thumb.width, height: v.thumb.height };
  return {
    src: v.url,
    src2x: v.url2x !== null && v.url2x !== v.url ? v.url2x : null,
    width: v.width,
    height: v.height,
  };
}

function shown(manifest: Manifest, options: ScreenshotOptions): Shown {
  checkManifest(manifest);
  if (typeof options !== "object" || options === null || Array.isArray(options))
    fail("screenshot options must be an object");
  const dims = dimensionsOption(options.dimensions);
  const valueOf = (key: string) => dims.find((d) => d.key === key)!.values.map((v) => v.key);
  if (typeof options.screen !== "string" || options.screen === "") fail("screenshot option screen is required");
  check(options, "group", (v) => typeof v === "string");
  check(options, "theme", (v) => typeof v === "string" && valueOf("theme").includes(v));
  check(options, "size", (v) => typeof v === "string" && valueOf("size").includes(v));
  check(options, "alt", (v) => typeof v === "string");
  check(options, "link", (v) => typeof v === "boolean");
  check(options, "thumb", (v) => typeof v === "boolean");
  check(options, "loading", (v) => v === "lazy" || v === "eager");
  const screen = options.screen;
  const has = (g: ManifestGroup) => g.items.some((item) => parseShot(item.name, dims).key === screen);
  let group: ManifestGroup | undefined;
  if (given(options.group)) {
    group = manifest.groups.find((g) => g.name === options.group);
    if (!group) fail(`the gallery manifest has no group ${options.group}`);
    if (!has(group)) fail(`gallery group ${group.name} has no screen ${screen}`);
  } else {
    group = manifest.groups.find(has);
    if (!group) fail(`the gallery manifest has no screen ${screen}`);
  }
  const model = buildModel(
    { groups: [{ name: group.name, title: group.title ?? null, items: screenItems(group, screen, dims) }] },
    { dimensions: options.dimensions as never, groups: options.groups ?? undefined },
  );
  const sc = model.groups[0].screens[0];
  // The values shown: each dimension's option, else the first value of the screen's first variant that has the values
  // chosen so far.
  const choice: Record<string, string> = {};
  const set = options as unknown as Record<string, string | null | undefined>;
  for (const d of model.dimensions) {
    const asked = d.key === "theme" || d.key === "size" ? set[d.key] : undefined;
    if (given(asked)) {
      choice[d.key] = asked!;
      continue;
    }
    const fits = sc.variants.find((v) => Object.keys(choice).every((k) => v.values[k] === choice[k]));
    choice[d.key] = (fits ?? sc.variants[0]).values[d.key];
  }
  const find = (c: Record<string, string>) =>
    sc.variants.find((v) => model.dimensions.every((d) => v.values[d.key] === c[d.key]));
  const v = find(choice);
  if (!v) {
    const keys = model.dimensions.map((d) => choice[d.key]).join(" ");
    fail(`gallery screen ${screen} in group ${group.name} has no ${keys} screenshot`);
  }
  // The dark shot, for readers whose setting is dark, when no theme was asked for.
  const darkChoice: Record<string, string> = {};
  for (const d of model.dimensions) darkChoice[d.key] = d.key === "theme" ? "dark" : choice[d.key];
  const found = !given(options.theme) && choice.theme !== "dark" ? find(darkChoice) : undefined;
  // Not when it's the same image (a screen whose names give no theme).
  const dv = found && (found.url !== v.url || found.url2x !== v.url2x) ? found : undefined;
  // The small copies only when every image shown has one, so light and dark readers see the same size.
  const thumb = options.thumb === true && v.thumb !== null && (!dv || dv.thumb !== null);
  return {
    light: pick(v, thumb),
    dark: dv ? pick(dv, thumb) : null,
    href: v.url,
    link: options.link === true,
    // A blank line would end the image in Markdown, or the HTML block the <picture> is in.
    alt: (given(options.alt) ? options.alt! : sc.title).replace(/[\t\n\r ]+/g, " ").replace(/^ | $/g, ""),
    loading: options.loading ?? "lazy",
  };
}

/** `url` with its 2x copy, as a srcset. */
function srcset(p: Picked): string {
  return p.src2x === null ? escapeHtml(p.src) : `${escapeHtml(p.src)}, ${escapeHtml(p.src2x)} 2x`;
}

function pictureHtml(s: Shown): string {
  const img =
    `<img src="${escapeHtml(s.light.src)}"` +
    (s.light.src2x !== null ? ` srcset="${srcset(s.light)}"` : "") +
    ` width="${s.light.width}" height="${s.light.height}" alt="${escapeHtml(s.alt)}" loading="${s.loading}" decoding="async">`;
  const open = s.link ? `<a href="${escapeHtml(s.href)}">` : "";
  const close = open ? "</a>" : "";
  if (!s.dark) return `${open}${img}${close}\n`;
  const source = `<source media="(prefers-color-scheme: dark)" srcset="${srcset(s.dark)}" width="${s.dark.width}" height="${s.dark.height}">`;
  return [`${open}<picture>`, source, img, `</picture>${close}`].join("\n") + "\n";
}

/** One screenshot as HTML: an <img>, or a <picture> with the dark shot for readers whose setting is dark. Throws when
 * the manifest or the options are invalid, or the screen has no shot for the values asked for. */
export function screenshot(manifest: Manifest, options: ScreenshotOptions): string {
  return pictureHtml(shown(manifest, options));
}

/** Markdown's backslash escape for every ASCII punctuation character. */
const markdownText = (s: string) => s.replace(/[!-/:-@[-`{-~]/g, (c) => `\\${c}`);
/** A link destination: the characters that would end it, start an escape or an entity, escaped. */
const markdownUrl = (s: string) => s.replace(/[\\()&]/g, (c) => `\\${c}`);

/** One screenshot for a README: Markdown's `![alt](url)`, linked when asked, or, when it has a dark shot, the HTML
 * <picture> (which GitHub and most Markdown renderers show as it is). */
export function screenshotMarkdown(manifest: Manifest, options: ScreenshotOptions): string {
  const s = shown(manifest, options);
  if (s.dark) return pictureHtml(s);
  const image = `![${markdownText(s.alt)}](${markdownUrl(s.light.src)})`;
  return (s.link ? `[${image}](${markdownUrl(s.href)})` : image) + "\n";
}
