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
}

export interface ScreenOptions {
  title?: string;
  caption?: string;
}
export interface GroupOptions {
  title?: string;
}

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
  /** Titles by group name, over the manifest's. */
  groups?: Record<string, GroupOptions>;
  /** Group names in the order they show; the rest follow in the manifest's order. */
  groupOrder?: string[];
  /** The "Powered by VisualCI" line. Default true. */
  credit?: boolean;
  /** "grid" (default): tabs per group, a grid of cards. "strip": every screen in one row that scrolls sideways, for
   * a homepage band. */
  layout?: Layout;
  /** Light and Dark buttons. Default true for the grid; the strip never has them. Without them the gallery follows
   * the page: `<html data-theme>`, else the reader's setting. */
  themeSwitch?: boolean;
  /** A link under the gallery, such as the strip's link to the full page. */
  seeAll?: { href: string; text?: string } | null;
}

export type Layout = "grid" | "strip";

export interface Variant {
  size: Size;
  theme: Theme;
  url: string;
  url2x: string | null;
  width: number;
  height: number;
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
  groups: Group[];
}

export const DEFAULT_TITLE = "Screenshots";

const SIZES: Size[] = ["desktop", "phone"];
const THEMES: Theme[] = ["light", "dark"];
const EXTENSION = /\.(png|jpe?g|webp)$/i;
const WIDTH_THEME = /^(\d+)-(light|dark)(-2x)?$/;
const SCREEN_THEME = /^(.+?)-(light|dark)(?:-(\d+))?(-2x)?$/;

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
 * is a phone and a landscape one a desktop. */
export function parseShot(name: string, width: number, height: number): Shot {
  const parts = name.replace(EXTENSION, "").split("/");
  const last = parts.pop()!;
  const folder = parts.join("/");
  const sized = (w: string | undefined): Size =>
    w !== undefined ? (Number(w) < 768 ? "phone" : "desktop") : height > width ? "phone" : "desktop";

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

/** The manifest as the gallery shows it (contract/SPEC.md). Throws when nothing in it can be shown. */
export function buildModel(manifest: Manifest, options: Options = {}): Model {
  if (!manifest || !Array.isArray(manifest.groups)) throw new Error("not a gallery manifest: it has no groups");
  const headingLevel = Math.min(Math.max(Math.trunc(options.headingLevel ?? 2), 1), 4);
  const title = options.title === undefined ? DEFAULT_TITLE : options.title;
  const slugs = new Set<string>();

  const groups: Group[] = [];
  for (const g of manifest.groups) {
    const screens = new Map<string, Map<string, Variant>>();
    for (const item of g.items ?? []) {
      const shot = parseShot(item.name, item.width, item.height);
      const variants = screens.get(shot.key) ?? new Map<string, Variant>();
      screens.set(shot.key, variants);
      for (const theme of shot.theme ? [shot.theme] : THEMES) {
        const id = `${shot.size}-${theme}`;
        const v = variants.get(id) ?? { size: shot.size, theme, url: "", url2x: null, width: 0, height: 0 };
        if (shot.x2) {
          if (v.url2x === null) v.url2x = item.url;
        } else if (v.url === "") {
          // An image wider than the width its name gives was taken at a higher density: shown at the name's width,
          // its height rounded half up in integers (the same in every language).
          const scaled = shot.cssWidth !== null && item.width > shot.cssWidth;
          const width = scaled ? shot.cssWidth! : item.width;
          const height = scaled ? Math.floor((2 * item.height * shot.cssWidth! + item.width) / (2 * item.width)) : item.height;
          Object.assign(v, { url: item.url, width, height });
        }
        variants.set(id, v);
      }
    }
    const keys = [...screens.keys()];
    const prefix = commonFolder(keys).length;
    const rank = rankBy(options.order);
    const list: Screen[] = keys
      .map((key) => {
        const variants = [...screens.get(key)!.values()]
          .filter((v) => v.url !== "")
          .sort((a, b) => SIZES.indexOf(a.size) - SIZES.indexOf(b.size) || THEMES.indexOf(a.theme) - THEMES.indexOf(b.theme));
        const set = options.screens?.[key];
        return {
          key,
          title: set?.title ?? humanize(key.split("/").slice(prefix)),
          caption: set?.caption ?? null,
          variants,
        };
      })
      .filter((s) => s.variants.length > 0)
      .sort((a, b) => rank(a.key) - rank(b.key) || compare(a.key, b.key));
    if (list.length === 0) continue;

    let slug = slugify(g.name);
    for (let n = 2; slugs.has(slug); n++) slug = `${slugify(g.name)}-${n}`;
    slugs.add(slug);
    groups.push({
      name: g.name,
      title: options.groups?.[g.name]?.title ?? g.title ?? g.name,
      slug,
      sizes: SIZES.filter((s) => list.some((sc) => sc.variants.some((v) => v.size === s))),
      screens: list,
    });
  }
  if (groups.length === 0) throw new Error("the gallery manifest has no screenshots to show");

  const groupRank = rankBy(options.groupOrder);
  const order = groups.map((g) => g.name);
  groups.sort((a, b) => groupRank(a.name) - groupRank(b.name) || order.indexOf(a.name) - order.indexOf(b.name));

  const layout: Layout = options.layout === "strip" ? "strip" : "grid";
  const seeAll = options.seeAll ? { href: options.seeAll.href, text: options.seeAll.text ?? SEE_ALL_TEXT } : null;
  return {
    layout,
    themeSwitch: layout === "grid" && options.themeSwitch !== false,
    seeAll,
    title,
    label: title ?? DEFAULT_TITLE,
    headingLevel,
    id: options.id ?? "vg",
    credit: options.credit ?? true,
    groups,
  };
}
