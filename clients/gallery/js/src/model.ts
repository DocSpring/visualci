// The manifest, grouped and paired: the step every renderer shares (contract/SPEC.md, "The model"). Pure: no DOM, no
// network, so it runs in the browser, at build time and in tests alike.

export type Theme = "light" | "dark";
export type Size = "desktop" | "phone";

/** VisualCI's public gallery manifest (https://visualci.com/docs/gallery/). */
export interface Manifest {
  project?: string;
  groups: ManifestGroup[];
}
export interface ManifestGroup {
  name: string;
  title?: string | null;
  items: ManifestItem[];
}
export interface ManifestItem {
  name: string;
  url: string;
  width: number;
  height: number;
  platform?: string;
  sha256?: string;
  since?: string;
  /** The image's size in bytes, when the server gives it. */
  bytes?: number;
  /** A small copy for the cards (VisualCI serves a 640 px WebP), when the server gives one. */
  thumb?: { url: string; width: number; height: number; bytes?: number };
}

export interface ScreenOptions {
  title?: string;
  caption?: string;
}
export interface GroupOptions {
  title?: string;
  /** The size of a shot whose name gives no width, over the image's shape (`desktop` for a Mac app's windows). */
  size?: Size;
  /** "cover" (default): the image fills its card, cropped at the bottom. "contain": shown whole and centred, for
   * windows. */
  fit?: Fit;
}

export type Fit = "cover" | "contain";

/** What a site can set. Every field is optional and JSON-shaped, so the server renderers take the same options. */
export interface Options {
  /** The gallery's heading and accessible name. Default "Screenshots"; null keeps the name but shows no heading. */
  title?: string | null;
  /** The level of the gallery's heading (2 by default); groups and cards take the levels below it. */
  headingLevel?: number;
  /** The prefix of every id in the markup, for more than one gallery on a page. Default "vg". */
  id?: string;
  /** Titles and captions by screen key (`ios/usage`, `overview`). */
  screens?: Record<string, ScreenOptions>;
  /** Screen keys in the order they show; the rest follow by key. */
  order?: string[];
  /** By group name: its title (over the manifest's), the size of shots whose names give no width, and how its images
   * fit their cards. */
  groups?: Record<string, GroupOptions>;
  /** Group names in the order they show; the rest follow in the manifest's order. */
  groupOrder?: string[];
  /** The "Screenshots by VisualCI" line. Default true. */
  credit?: boolean;
  /** "grid" (default): tabs per group, a grid of cards. "strip": every screen in one row that scrolls sideways, for
   * a homepage band. */
  layout?: Layout;
  /** Light and Dark buttons. Default true for the grid; the strip never has them. Without them the gallery follows
   * the page: `<html data-theme>`, else the reader's setting. */
  themeSwitch?: boolean;
  /** A link under the gallery, such as the strip's link to the full page. */
  seeAll?: { href: string; text?: string } | null;
  /** Predictive preloading of the images a reader is likely to look at next. Default true; false turns it off; an
   * object sets its own caps (the rest keep their defaults). */
  preload?: boolean | PreloadCaps;
}

/** The preloader's limits: `fold` above-the-fold thumbnails always load; past them at most `count` images and
 * `bytes` bytes; `parallel` requests at once. */
export interface PreloadCaps {
  fold?: number;
  count?: number;
  bytes?: number;
  parallel?: number;
}
export const PRELOAD_DEFAULTS = { fold: 250, count: 500, bytes: 50_000_000, parallel: 4 };
const PRELOAD_KEYS = ["fold", "count", "bytes", "parallel"] as const;
/** The largest cap, so every language holds it exactly. */
const MAX_CAP = 1_000_000_000_000;

export type Layout = "grid" | "strip";

export interface Variant {
  size: Size;
  theme: Theme;
  url: string;
  url2x: string | null;
  width: number;
  height: number;
  /** Bytes of `url` and `url2x`, when the manifest gives them. */
  bytes: number | null;
  bytes2x: number | null;
  /** The cards' small copy, when the manifest gives one; the full-size view shows `url`. */
  thumb: Thumb | null;
}

export interface Thumb {
  url: string;
  width: number;
  height: number;
  bytes: number | null;
}
export interface Screen {
  key: string;
  title: string;
  caption: string | null;
  variants: Variant[];
}
export interface Group {
  name: string;
  title: string;
  slug: string;
  fit: Fit;
  sizes: Size[];
  screens: Screen[];
}
export interface Model {
  layout: Layout;
  themeSwitch: boolean;
  seeAll: { href: string; text: string } | null;
  title: string | null;
  label: string;
  headingLevel: number;
  id: string;
  credit: boolean;
  /** null: preloading with the defaults. "off": none. Else the caps, every one filled in. */
  preload: null | "off" | Required<PreloadCaps>;
  groups: Group[];
}

export const DEFAULT_TITLE = "Screenshots";

const SIZES: Size[] = ["desktop", "phone"];
const THEMES: Theme[] = ["light", "dark"];
// Whole-string matches, ASCII digits only and "any character" including line breaks, so every language's regex
// engine agrees (contract/SPEC.md, "A shot's name").
const EXTENSION = /\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])$/;
const WIDTH_THEME = /^([0-9]+)-(light|dark)(-2x)?$/;
const SCREEN_THEME = /^([\s\S]+?)-(light|dark)(?:-([0-9]+))?(-2x)?$/;

export const SEE_ALL_TEXT = "See all screenshots";

export interface Shot {
  /** The screen's key: the name without its theme, width and 2x parts. */
  key: string;
  /** null when the name says nothing: the shot stands for both themes. */
  theme: Theme | null;
  size: Size;
  x2: boolean;
  /** The CSS width the name gives (`-1440`), or null. */
  cssWidth: number | null;
}

/** How a manifest name pairs: `<screen>-<theme>[-<width>][-2x]`, or `<screen>/<width>-<theme>[-2x]`. A name in
 * neither shape is a screen of its own, in both themes. Under 768 wide is a phone; with no width, a portrait image
 * is a phone and a landscape one a desktop, unless `size` says. */
export function parseShot(name: string, width: number, height: number, size?: Size): Shot {
  const parts = name.replace(EXTENSION, "").split("/");
  const last = parts.pop()!;
  const folder = parts.join("/");
  const sized = (w: string | undefined): Size =>
    w !== undefined ? (Number(w) < 768 ? "phone" : "desktop") : (size ?? (height > width ? "phone" : "desktop"));

  const css = (w: string | undefined) => (w !== undefined ? Number(w) : null);

  let m = WIDTH_THEME.exec(last);
  if (m && folder) {
    return { key: folder, theme: m[2] as Theme, size: sized(m[1]), x2: !!m[3], cssWidth: css(m[1]) };
  }
  m = SCREEN_THEME.exec(last);
  if (m) {
    const key = folder ? `${folder}/${m[1]}` : m[1];
    return { key, theme: m[2] as Theme, size: sized(m[3]), x2: !!m[4], cssWidth: css(m[3]) };
  }
  return { key: folder ? `${folder}/${last}` : last, theme: null, size: sized(undefined), x2: false, cssWidth: null };
}

/** `billing/free` → "Billing, free". */
export function humanize(segments: string[]): string {
  const text = segments.map((s) => s.replace(/[-_]+/g, " ").replace(/^ +| +$/g, "")).join(", ");
  const first = text.codePointAt(0);
  if (first === undefined) return text;
  const head = String.fromCodePoint(first);
  return head.toUpperCase() + text.slice(head.length);
}

/** A group's name as an id: ASCII lower case, runs of anything else as one hyphen. */
export function slugify(name: string): string {
  return name.replace(/[A-Z]/g, (c) => c.toLowerCase()).replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "group";
}

function commonFolder(keys: string[]): string[] {
  const folders = keys.map((k) => k.split("/").slice(0, -1));
  if (folders.length === 0) return [];
  let common = folders[0];
  for (const f of folders.slice(1)) {
    let i = 0;
    while (i < common.length && i < f.length && common[i] === f[i]) i++;
    common = common.slice(0, i);
  }
  return common;
}

function rankBy(order: string[] | undefined) {
  const list = order ?? [];
  return (key: string) => {
    const i = list.indexOf(key);
    return i === -1 ? list.length : i;
  };
}

/** By code point, as Ruby, Python and Rust compare strings (JavaScript's < compares UTF-16 units). */
function compare(a: string, b: string): number {
  const x = Array.from(a, (c) => c.codePointAt(0)!);
  const y = Array.from(b, (c) => c.codePointAt(0)!);
  for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}

/** A URL a page may link to or load: http or https, with no spaces or control characters (which browsers strip,
 * so `java\tscript:` would still run). */
const ABSOLUTE = /^[hH][tT][tT][pP][sS]?:\/\/[^\x00-\x20\x7f]+$/;
/** A link that's absolute (as above) or relative: no scheme, no spaces or control characters. */
function safeHref(value: string): boolean {
  return ABSOLUTE.test(value) || (value !== "" && !/[\x00-\x20\x7f]/.test(value) && !/^[A-Za-z][A-Za-z0-9+.-]*:/.test(value));
}
const ID = /^[A-Za-z][A-Za-z0-9_-]*$/;

function fail(message: string): never {
  throw new Error(message);
}
const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
/** A width or height: a whole number from 1 to MAX_SIZE, so the density maths stays exact in every language. */
export const MAX_SIZE = 1_000_000;
const isSize = (v: unknown) => typeof v === "number" && Number.isInteger(v) && v > 0 && v <= MAX_SIZE;
/** An option's value, with null meaning absent. */
function opt<T>(value: T | null | undefined, check: (v: T) => boolean, what: string): T | undefined {
  if (value === null || value === undefined) return undefined;
  if (!check(value)) fail(`gallery option ${what} is invalid`);
  return value;
}
const isString = (v: unknown) => typeof v === "string";
/** A size in bytes: a whole number up to 10^12, exact in every language. */
const isBytes = (v: unknown) => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 1_000_000_000_000;
const isStrings = (v: unknown) => Array.isArray(v) && v.every(isString);
const isTexts = (keys: string[]) => (v: unknown) =>
  isObject(v) &&
  Object.values(v).every(
    (entry) => isObject(entry) && Object.entries(entry).every(([k, x]) => keys.includes(k) && (x === null || isString(x))),
  );

/** The manifest's shape (contract/SPEC.md, "Validation"): anything else is refused. */
function checkManifest(manifest: unknown): asserts manifest is Manifest {
  if (!isObject(manifest) || !Array.isArray(manifest.groups)) fail("not a gallery manifest: it has no groups");
  manifest.groups.forEach((g: unknown, i: number) => {
    if (!isObject(g) || typeof g.name !== "string" || g.name === "") fail(`gallery manifest group ${i} has no name`);
    if (g.title !== undefined && g.title !== null && typeof g.title !== "string") fail(`gallery manifest group ${g.name}: its title isn't a string`);
    if (!Array.isArray(g.items)) fail(`gallery manifest group ${g.name} has no items`);
    g.items.forEach((item: unknown, j: number) => {
      const where = `gallery manifest group ${g.name}, item ${j}`;
      if (!isObject(item) || typeof item.name !== "string" || item.name === "") fail(`${where} has no name`);
      if (typeof item.url !== "string" || !ABSOLUTE.test(item.url)) fail(`${where} (${item.name}): its url isn't an http(s) URL`);
      if (!isSize(item.width) || !isSize(item.height)) fail(`${where} (${item.name}): its width and height aren't whole numbers from 1 to 1000000`);
      if (item.bytes !== undefined && item.bytes !== null && !isBytes(item.bytes)) fail(`${where} (${item.name}): its bytes isn't a whole number`);
      const t = item.thumb;
      if (t !== undefined && t !== null) {
        if (
          !isObject(t) ||
          typeof t.url !== "string" ||
          !ABSOLUTE.test(t.url) ||
          !isSize(t.width) ||
          !isSize(t.height) ||
          (t.bytes !== undefined && t.bytes !== null && !isBytes(t.bytes))
        ) {
          fail(`${where} (${item.name}): its thumb needs an http(s) url, a width and a height`);
        }
      }
    });
  });
}

/** The manifest as the gallery shows it (contract/SPEC.md). Throws when it or the options are invalid, or nothing in
 * it can be shown. */
export function buildModel(manifest: Manifest, options: Options = {}): Model {
  checkManifest(manifest);
  if (!isObject(options)) fail("gallery options must be an object");
  const o = options as Record<string, never>;
  const level = opt<number>(o.headingLevel, (v) => Number.isInteger(v), "headingLevel") ?? 2;
  const headingLevel = Math.min(Math.max(level, 1), 4);
  const title = o.title === undefined ? DEFAULT_TITLE : opt<string>(o.title, isString, "title") ?? null;
  const id = opt<string>(o.id, (v) => isString(v) && ID.test(v), "id") ?? "vg";
  const screensOpt = opt<Record<string, ScreenOptions>>(o.screens, isTexts(["title", "caption"]), "screens") ?? {};
  const groupsOpt =
    opt<Record<string, GroupOptions>>(
      o.groups,
      (v) =>
        isObject(v) &&
        Object.values(v).every(
          (entry) =>
            isObject(entry) &&
            Object.entries(entry).every(
              ([k, x]) =>
                (k === "title" && (x === null || isString(x))) ||
                (k === "size" && (x === null || (SIZES as unknown[]).includes(x))) ||
                (k === "fit" && (x === null || x === "cover" || x === "contain")),
            ),
        ),
      "groups",
    ) ?? {};
  const order = opt<string[]>(o.order, isStrings, "order");
  const groupOrder = opt<string[]>(o.groupOrder, isStrings, "groupOrder");
  const credit = opt<boolean>(o.credit, (v) => typeof v === "boolean", "credit") ?? true;
  const themeSwitchOpt = opt<boolean>(o.themeSwitch, (v) => typeof v === "boolean", "themeSwitch") ?? true;
  const layout = opt<Layout>(o.layout, (v) => v === "grid" || v === "strip", "layout") ?? "grid";
  const seeAllOpt = opt<{ href: string; text?: string | null }>(
    o.seeAll,
    (v) => isObject(v) && isString(v.href) && safeHref(v.href) && (v.text === undefined || v.text === null || isString(v.text)),
    "seeAll",
  );
  const preloadOpt = opt<boolean | PreloadCaps>(
    o.preload,
    (v) =>
      typeof v === "boolean" ||
      (isObject(v) &&
        Object.entries(v).every(
          ([k, x]) =>
            (PRELOAD_KEYS as readonly string[]).includes(k) &&
            (x === null ||
              (typeof x === "number" && Number.isInteger(x) && x >= (k === "parallel" ? 1 : 0) && x <= (k === "parallel" ? 8 : MAX_CAP))),
        )),
    "preload",
  );
  const preload: Model["preload"] =
    preloadOpt === undefined || preloadOpt === true
      ? null
      : preloadOpt === false
        ? "off"
        : {
            fold: (preloadOpt as PreloadCaps).fold ?? PRELOAD_DEFAULTS.fold,
            count: (preloadOpt as PreloadCaps).count ?? PRELOAD_DEFAULTS.count,
            bytes: (preloadOpt as PreloadCaps).bytes ?? PRELOAD_DEFAULTS.bytes,
            parallel: (preloadOpt as PreloadCaps).parallel ?? PRELOAD_DEFAULTS.parallel,
          };
  const slugs = new Set<string>();

  const groups: Group[] = [];
  for (const g of manifest.groups) {
    const groupSet = Object.prototype.hasOwnProperty.call(groupsOpt, g.name) ? groupsOpt[g.name] : undefined;
    const screens = new Map<string, Map<string, Variant>>();
    for (const item of g.items) {
      const shot = parseShot(item.name, item.width, item.height, groupSet?.size ?? undefined);
      const variants = screens.get(shot.key) ?? new Map<string, Variant>();
      screens.set(shot.key, variants);
      for (const theme of shot.theme ? [shot.theme] : THEMES) {
        const vid = `${shot.size}-${theme}`;
        const v = variants.get(vid) ?? {
          size: shot.size,
          theme,
          url: "",
          url2x: null,
          width: 0,
          height: 0,
          bytes: null,
          bytes2x: null,
          thumb: null,
        } as Variant;
        if (shot.x2) {
          if (v.url2x === null) {
            v.url2x = item.url;
            v.bytes2x = item.bytes ?? null;
          }
        } else if (v.url === "") {
          // An image wider than the width its name gives was taken at a higher density: shown at the name's width,
          // its height rounded half up in integers (the same in every language).
          const scaled = shot.cssWidth !== null && item.width > shot.cssWidth;
          const width = scaled ? shot.cssWidth! : item.width;
          const height = scaled ? Math.floor((2 * item.height * shot.cssWidth! + item.width) / (2 * item.width)) : item.height;
          const t = item.thumb;
          const thumb = t ? { url: t.url, width: t.width, height: t.height, bytes: t.bytes ?? null } : null;
          Object.assign(v, { url: item.url, width, height, bytes: item.bytes ?? null, thumb });
        }
        variants.set(vid, v);
      }
    }
    // The screens that have something to show; titles are made from these keys only.
    const kept = Array.from(screens)
      .map(([key, variants]) => ({
        key,
        variants: Array.from(variants.values())
          .filter((v) => v.url !== "")
          .sort((a, b) => SIZES.indexOf(a.size) - SIZES.indexOf(b.size) || THEMES.indexOf(a.theme) - THEMES.indexOf(b.theme)),
      }))
      .filter((sc) => sc.variants.length > 0);
    // A screen shows both themes at each of its sizes: one theme's image never stands in for the other's.
    for (const sc of kept) {
      for (const v of sc.variants) {
        if (!sc.variants.some((o) => o.size === v.size && o.theme !== v.theme)) {
          fail(`gallery screen ${sc.key} in group ${g.name} has a ${v.theme} ${v.size} screenshot but no ${v.theme === "light" ? "dark" : "light"} one`);
        }
      }
    }
    if (kept.length === 0) continue;
    const prefix = commonFolder(kept.map((sc) => sc.key)).length;
    const rank = rankBy(order);
    const list: Screen[] = kept
      .map(({ key, variants }) => {
        const set = Object.prototype.hasOwnProperty.call(screensOpt, key) ? screensOpt[key] : undefined;
        return {
          key,
          title: set?.title ?? humanize(key.split("/").slice(prefix)),
          caption: set?.caption ?? null,
          variants,
        };
      })
      .sort((a, b) => rank(a.key) - rank(b.key) || compare(a.key, b.key));

    let slug = slugify(g.name);
    for (let n = 2; slugs.has(slug); n++) slug = `${slugify(g.name)}-${n}`;
    slugs.add(slug);
    groups.push({
      name: g.name,
      title: groupSet?.title ?? g.title ?? g.name,
      slug,
      fit: groupSet?.fit ?? "cover",
      sizes: SIZES.filter((sz) => list.some((sc) => sc.variants.some((v) => v.size === sz))),
      screens: list,
    });
  }
  if (groups.length === 0) fail("the gallery manifest has no screenshots to show");

  // Named groups first; the rest keep the manifest's order (the sort is stable).
  const groupRank = rankBy(groupOrder);
  groups.sort((a, b) => groupRank(a.name) - groupRank(b.name));

  return {
    layout,
    themeSwitch: layout === "grid" && themeSwitchOpt,
    seeAll: seeAllOpt ? { href: seeAllOpt.href, text: seeAllOpt.text ?? SEE_ALL_TEXT } : null,
    title,
    label: title ?? DEFAULT_TITLE,
    headingLevel,
    id,
    credit,
    preload,
    groups,
  };
}
