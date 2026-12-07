// The manifest, grouped and paired: the step every renderer shares (contract/SPEC.md, "The model"). Pure: no DOM, no
// network, so it runs in the browser, at build time and in tests alike.

import { colorOf, thumbhashOf } from "./item.js";

/** A dimension's value key, such as `light`, `phone` or `fr`. */
export type Theme = string;
export type Size = string;

/** VisualCI's public gallery manifest (https://visualci.com/docs/gallery/). */
export interface Manifest {
  project?: string;
  groups: ManifestGroup[];
  /** The releases the project reported, newest first (https://visualci.com/docs/gallery/versions/). */
  versions?: ManifestVersion[] | null;
  /** In a version's own manifest: which version it is. */
  version?: { key?: string | null; label?: string; released_at?: string } | null;
}
export interface ManifestVersion {
  key: string;
  label: string;
  released_at?: string;
  /** The version's own manifest: `…/<project>/gallery@<key>.json`. */
  manifest: string;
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
  /** The page of the VisualCI snapshot this picture came from (a public project's manifest only). */
  snapshot?: string;
  /** The image's size in bytes, when the server gives it. */
  bytes?: number;
  /** A small copy for the cards (VisualCI serves a 640 px WebP), when the server gives one. */
  thumb?: { url: string; width: number; height: number; bytes?: number };
  /** The image's average colour, `#rrggbb`: the cards' and the full-size view's background until it loads. */
  color?: string;
  /** A ThumbHash of the image (https://evanw.github.io/thumbhash/), base64: a blurred preview until it loads. */
  thumbhash?: string;
}

export interface ScreenOptions {
  title?: string;
  caption?: string;
}
export interface GroupOptions {
  title?: string;
  /** The size of a shot whose name gives none, over the image's shape (`desktop` for a Mac app's windows). */
  size?: Size;
  /** "cover" (default): the image fills its card, cropped at the bottom. "contain": shown whole and centred, for
   * windows. */
  fit?: Fit;
}

export type Fit = "cover" | "contain";

/** A way a screen's shots differ (contract/SPEC.md, "Dimensions"). `theme` and `size` are built in; an entry with
 * one of their keys changes it, any other key adds a dimension. */
export interface DimensionOptions {
  key: string;
  label?: string | null;
  missing?: Missing | null;
  values?: { key: string; label?: string | null; below?: number | null }[] | null;
}
/** What a card does with no shot for the chosen value: "error" (every screen needs every value), "hide" (the card
 * isn't shown), "first" (it shows its own first value). */
export type Missing = "error" | "hide" | "first";
export type Shape = "landscape" | "portrait";
export interface DimensionValue {
  key: string;
  label: string;
  below: number | null;
  /** Size values only: the shape of most of their images. */
  shape: Shape | null;
}
export interface Dimension {
  key: string;
  label: string;
  missing: Missing;
  values: DimensionValue[];
}

/** What a site can set. Every field is optional and JSON-shaped, so the server renderers take the same options. */
export interface Options {
  /** The gallery's heading and accessible name. Default "Screenshots"; null keeps the name but shows no heading. */
  title?: string | null;
  /** The level of the gallery's heading (2 by default); groups and cards take the levels below it. */
  headingLevel?: number;
  /** The prefix of every id in the markup, for more than one gallery on a page. Default "vg". */
  id?: string;
  /** The dimensions over the built-in theme and size: a language, a plan, more themes or sizes. */
  dimensions?: DimensionOptions[];
  /** Titles and captions by screen key (`ios/usage`, `overview`). */
  screens?: Record<string, ScreenOptions>;
  /** Screen keys in the order they show; the rest follow by key. */
  order?: string[];
  /** By group name: its title (over the manifest's), the size of shots whose names give no width, and how its images
   * fit their cards. */
  groups?: Record<string, GroupOptions>;
  /** Group names in the order they show; the rest follow in the manifest's order. */
  groupOrder?: string[];
  /** The "Screenshots by VisualCI" line. Default false. */
  credit?: boolean;
  /** "grid" (default): tabs per group, a grid of cards. "strip": every screen in one row that scrolls sideways, for
   * a homepage band. */
  layout?: Layout;
  /** The theme's switch. Default true for the grid; the strip never has one. Without it the gallery follows the
   * page: `<html data-theme>`, else the reader's setting. */
  themeSwitch?: boolean;
  /** A link under the gallery, such as the strip's link to the full page. */
  seeAll?: { href: string; text?: string } | null;
  /** Predictive preloading of the images a reader is likely to look at next. Default true; false turns it off; an
   * object sets its own caps (the rest keep their defaults). */
  preload?: boolean | PreloadCaps;
  /** The URL's hash names the shown tab, the open screen and the chosen values, so a link opens them. Default false:
   * the gallery leaves the page's URL alone. */
  deepLinks?: boolean;
  /** The gallery's own words, for another language or another tone: any of TEXT_DEFAULTS' keys. */
  text?: Partial<Text> | null;
  /** The search box over the grid, which filters cards by title and caption across tabs. A number (default 40): shown
   * once the gallery has that many screens; true, always; false, never. The strip has none. */
  search?: boolean | number;
  /** Zoom in the full-size view: pinch, ctrl-wheel, double-click and the + and - keys, with no buttons. Default true. */
  zoom?: boolean;
  /** Previous and next in the full-size view go round, from the last screen to the first and back. Default true;
   * false stops them at the ends. */
  wrap?: boolean;
  /** How the full-size view goes from one picture to the next: "none" (an instant swap), "slide" (the old one leaves
   * to the left as the new one comes in from the right; mirrored going back) or "crossfade". One for every device, or
   * an object setting any of mobile, tablet and desktop (see DEVICES). Default: slide on mobile and tablet, none on
   * desktop. Every kind waits for the next picture to decode; prefers-reduced-motion turns it off. */
  transition?: TransitionKind | PerDevice<TransitionKind>;
  /** The transition's length in milliseconds, 0 to 5000, for every device or per device. Default: 250 for slide,
   * 150 for crossfade. */
  transitionDuration?: number | PerDevice<number>;
  /** A New badge on screens whose picture changed in the last `days` days (true: 30). Default false. */
  newBadges?: boolean | number;
  /** The Version switch, when the manifest lists versions: Latest and each reported release. Default false. The grid
   * only. */
  versions?: boolean;
}

export type TransitionKind = "none" | "slide" | "crossfade";
/** The devices a transition can differ on. Mobile: a coarse pointer and a viewport under 768 px wide; tablet: a
 * coarse pointer, wider; desktop: a fine pointer. */
export const DEVICES = ["mobile", "tablet", "desktop"] as const;
export type Device = (typeof DEVICES)[number];
export type PerDevice<T> = { [d in Device]?: T | null };
/** The transition's length when the options set none, per kind. */
export const TRANSITION_MS: Record<TransitionKind, number> = { none: 0, slide: 250, crossfade: 150 };
/** The transition per device when the options set none. */
export const TRANSITION_DEFAULTS: Record<Device, TransitionKind> = {
  mobile: "slide",
  tablet: "slide",
  desktop: "none",
};
const KINDS = ["none", "slide", "crossfade"];

/** The options' names, in the contract's order: what the Version switch carries to the browser. */
const OPTION_KEYS = [
  "title",
  "headingLevel",
  "id",
  "dimensions",
  "screens",
  "order",
  "groups",
  "groupOrder",
  "credit",
  "layout",
  "themeSwitch",
  "seeAll",
  "preload",
  "deepLinks",
  "text",
  "search",
  "zoom",
  "wrap",
  "transition",
  "transitionDuration",
  "newBadges",
  "versions",
];

/** The gallery's own words. `{title}` in `open` and `change` is the screen's title; `{link}` in `credit` is the link to
 * VisualCI. `label` is the default title, and the gallery's name when its title is null. `and` joins the values in
 * an image's alt text. */
export interface Text {
  label: string;
  open: string;
  previous: string;
  next: string;
  close: string;
  back: string;
  forward: string;
  credit: string;
  and: string;
  search: string;
  empty: string;
  new: string;
  change: string;
  version: string;
  latest: string;
}
export const TEXT_DEFAULTS: Text = {
  label: "Screenshots",
  open: "{title}: view full size",
  previous: "Previous screen",
  next: "Next screen",
  close: "Close",
  back: "Scroll back",
  forward: "Scroll forward",
  credit: "Screenshots by {link}",
  and: " and ",
  search: "Search screens",
  empty: "No screens match",
  new: "New",
  change: "New in {title}: see what changed",
  version: "Version",
  latest: "Latest",
};
/** The search box's default threshold: shown once the gallery has this many screens. */
export const SEARCH_FROM = 40;
/** The New badge's default window, in days. */
export const NEW_DAYS = 30;
const TEXT_KEYS = Object.keys(TEXT_DEFAULTS) as (keyof Text)[];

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
  /** A value key per dimension, in the dimensions' order. */
  values: Record<string, string>;
  url: string;
  url2x: string | null;
  width: number;
  height: number;
  /** Bytes of `url` and `url2x`, when the manifest gives them. */
  bytes: number | null;
  bytes2x: number | null;
  /** The cards' small copy, when the manifest gives one; the full-size view shows `url`. */
  thumb: Thumb | null;
  /** The placeholders until the image loads: its average colour (`#rrggbb`, lower case) and its ThumbHash (base64). */
  color: string | null;
  thumbhash: string | null;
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
  /** The newest `since` of the manifest items it's made from (the last time one of its pictures changed), or null. */
  since: string | null;
  /** The page of the snapshot its newest picture came from (`snapshot` of an item with that `since`), or null. */
  change: string | null;
  variants: Variant[];
}
export interface Group {
  name: string;
  title: string;
  slug: string;
  fit: Fit;
  /** The value keys the group has, per dimension. */
  values: Record<string, string[]>;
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
  deepLinks: boolean;
  text: Text;
  /** Whether the grid shows its search box. */
  search: boolean;
  zoom: boolean;
  wrap: boolean;
  /** Resolved per device: the option, else TRANSITION_DEFAULTS. */
  transition: Record<Device, TransitionKind>;
  /** Resolved per device: the option, else the device's kind's TRANSITION_MS. */
  transitionDuration: Record<Device, number>;
  /** The New badge's window in days, or null: no badges. */
  newBadges: number | null;
  dimensions: Dimension[];
  groups: Group[];
  /** The Version switch, or null: none. */
  versions: Versions | null;
}
export interface Versions {
  /** The key of the version shown: a listed version's, or "latest". */
  current: string;
  /** The main manifest's URL, Latest's. */
  latest: string;
  /** The options as canonical JSON, for the browser to build another version's gallery the same way. */
  options: string;
  list: { key: string; label: string; manifest: string }[];
}

export const DEFAULT_DIMENSIONS: Dimension[] = [
  {
    key: "theme",
    label: "Theme",
    missing: "error",
    values: [
      { key: "light", label: "Light", below: null, shape: null },
      { key: "dark", label: "Dark", below: null, shape: null },
    ],
  },
  {
    key: "size",
    label: "Screen size",
    missing: "hide",
    values: [
      { key: "desktop", label: "Desktop", below: null, shape: null },
      { key: "phone", label: "Phone", below: 768, shape: null },
    ],
  },
];
// Whole-string matches, ASCII digits only, so every language's regex engine agrees (contract/SPEC.md, "A shot's
// name").
const EXTENSION = /\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])$/;
const KEY = /^[a-z0-9]+(-[a-z0-9]+)*$/;
const DIGITS = /^[0-9]+$/;

export const SEE_ALL_TEXT = "See all screenshots";

export interface Shot {
  /** The screen's key: the name without its values, width and 2x. */
  key: string;
  /** The value the name gives, by dimension key; a dimension it gives none of stands for every value. */
  values: Record<string, string>;
  x2: boolean;
  /** The CSS width the name gives (`-1440`), or null. */
  cssWidth: number | null;
}

/** How a manifest name pairs: trailing `-`-separated tokens that are value keys, a CSS width and `2x` are peeled off
 * the end, and the rest is the screen's key (contract/SPEC.md, "A shot's name"). */
export function parseShot(name: string, dimensions: Dimension[] = DEFAULT_DIMENSIONS): Shot {
  const base = name.replace(EXTENSION, "");
  const parts = base.split("/");
  const last = parts.pop()!;
  const folder = parts.join("/");
  const owner = new Map<string, string>();
  for (const d of dimensions) for (const v of d.values) owner.set(v.key, d.key);
  const tokens = last.split("-");
  let x2 = false;
  if (tokens.length > 0 && tokens[tokens.length - 1] === "2x") {
    tokens.pop();
    x2 = true;
  }
  const values: Record<string, string> = {};
  let cssWidth: number | null = null;
  let named = false;
  for (;;) {
    let peeled = false;
    for (let n = tokens.length; n >= 1; n--) {
      const candidate = tokens.slice(tokens.length - n).join("-");
      const dim = owner.get(candidate);
      if (dim !== undefined && !Object.prototype.hasOwnProperty.call(values, dim)) {
        values[dim] = candidate;
        tokens.splice(tokens.length - n, n);
        named = peeled = true;
        break;
      }
    }
    if (peeled) continue;
    if (cssWidth === null && tokens.length > 0 && DIGITS.test(tokens[tokens.length - 1])) {
      cssWidth = Number(tokens.pop());
      continue;
    }
    break;
  }
  // `<screen>/<width>` (the last part only a width, under a folder) pairs by its folder, as a theme-less app names its
  // sizes; a width alone after other words (`overview-1440`) stays part of the name.
  const widthOnly = cssWidth !== null && tokens.length === 0 && folder !== "";
  if ((!named && !widthOnly) || (tokens.length === 0 && folder === ""))
    return { key: base, values: {}, x2: false, cssWidth: null };
  const rest = tokens.join("-");
  const key = tokens.length === 0 ? folder : folder ? `${folder}/${rest}` : rest;
  return { key, values, x2, cssWidth };
}

/** A shot's size: the one its name gives, else the one its CSS width falls under, else the group's, else by the
 * image's shape. */
function sizeOf(
  shot: Shot,
  sizes: DimensionValue[],
  width: number,
  height: number,
  groupSize: string | undefined,
): string {
  if (Object.prototype.hasOwnProperty.call(shot.values, "size")) return shot.values.size;
  const open = sizes.find((v) => v.below === null)!.key;
  const bounded = sizes.filter((v) => v.below !== null).sort((a, b) => a.below! - b.below!);
  if (shot.cssWidth !== null) return bounded.find((v) => shot.cssWidth! < v.below!)?.key ?? open;
  if (groupSize !== undefined) return groupSize;
  return height > width && bounded.length > 0 ? bounded[0].key : open;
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
  return (
    name
      .replace(/[A-Z]/g, (c) => c.toLowerCase())
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "group"
  );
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
  return (
    ABSOLUTE.test(value) || (value !== "" && !/[\x00-\x20\x7f]/.test(value) && !/^[A-Za-z][A-Za-z0-9+.-]*:/.test(value))
  );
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
    (entry) =>
      isObject(entry) && Object.entries(entry).every(([k, x]) => keys.includes(k) && (x === null || isString(x))),
  );

/** The manifest's shape (contract/SPEC.md, "Validation"): anything else is refused. */
export function checkManifest(manifest: unknown): asserts manifest is Manifest {
  if (!isObject(manifest) || !Array.isArray(manifest.groups)) fail("not a gallery manifest: it has no groups");
  manifest.groups.forEach((g: unknown, i: number) => {
    if (!isObject(g) || typeof g.name !== "string" || g.name === "") fail(`gallery manifest group ${i} has no name`);
    if (g.title !== undefined && g.title !== null && typeof g.title !== "string")
      fail(`gallery manifest group ${g.name}: its title isn't a string`);
    if (!Array.isArray(g.items)) fail(`gallery manifest group ${g.name} has no items`);
    g.items.forEach((item: unknown, j: number) => {
      const where = `gallery manifest group ${g.name}, item ${j}`;
      if (!isObject(item) || typeof item.name !== "string" || item.name === "") fail(`${where} has no name`);
      if (typeof item.url !== "string" || !ABSOLUTE.test(item.url))
        fail(`${where} (${item.name}): its url isn't an http(s) URL`);
      if (!isSize(item.width) || !isSize(item.height))
        fail(`${where} (${item.name}): its width and height aren't whole numbers from 1 to 1000000`);
      if (item.bytes !== undefined && item.bytes !== null && !isBytes(item.bytes))
        fail(`${where} (${item.name}): its bytes isn't a whole number`);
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
  const versions = manifest.versions;
  const version = manifest.version;
  const seen = new Set<string>();
  const valid =
    (versions === undefined ||
      versions === null ||
      (Array.isArray(versions) &&
        versions.every((v: unknown) => {
          if (!isObject(v) || !isString(v.key) || !KEY.test(v.key as string) || v.key === "latest") return false;
          if (seen.has(v.key as string)) return false;
          seen.add(v.key as string);
          return (
            isString(v.label) &&
            v.label !== "" &&
            isString(v.manifest) &&
            ABSOLUTE.test(v.manifest as string) &&
            (v.manifest as string).endsWith(`@${v.key as string}.json`)
          );
        }))) &&
    (version === undefined ||
      version === null ||
      (isObject(version) && (version.key === undefined || version.key === null || isString(version.key))));
  if (!valid) fail("the gallery manifest's versions are invalid");
}

/** JSON with every object's keys sorted by code point and no white space: the same bytes in every language. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return "[" + value.map(canonical).join(",") + "]";
  if (isObject(value)) {
    const keys = Object.keys(value)
      .filter((k) => value[k] !== undefined)
      .sort(compare);
    return "{" + keys.map((k) => JSON.stringify(k) + ":" + canonical(value[k])).join(",") + "}";
  }
  return JSON.stringify(value);
}

/** The options as the Version switch carries them: those of the contract's table that are set (a null title too). */
export function optionsJson(options: Options): string {
  const o = options as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const k of OPTION_KEYS) {
    if (o[k] !== undefined && (o[k] !== null || k === "title")) out[k] = o[k];
  }
  return canonical(out);
}

/** The manifest as the gallery shows it (contract/SPEC.md). Throws when it or the options are invalid, or nothing in
 * it can be shown. */
export function buildModel(manifest: Manifest, options: Options = {}): Model {
  checkManifest(manifest);
  if (!isObject(options)) fail("gallery options must be an object");
  const o = options as Record<string, never>;
  const level = opt<number>(o.headingLevel, (v) => Number.isInteger(v), "headingLevel") ?? 2;
  const headingLevel = Math.min(Math.max(level, 1), 4);
  const titleOpt = o.title === undefined ? undefined : (opt<string>(o.title, isString, "title") ?? null);
  const id = opt<string>(o.id, (v) => isString(v) && ID.test(v), "id") ?? "vg";
  const dimensions = dimensionsOption(o.dimensions);
  const sizeValues = dimensions.find((d) => d.key === "size")!.values;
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
                (k === "size" && (x === null || sizeValues.some((v) => v.key === x))) ||
                (k === "fit" && (x === null || x === "cover" || x === "contain")),
            ),
        ),
      "groups",
    ) ?? {};
  const order = opt<string[]>(o.order, isStrings, "order");
  const groupOrder = opt<string[]>(o.groupOrder, isStrings, "groupOrder");
  const credit = opt<boolean>(o.credit, (v) => typeof v === "boolean", "credit") ?? false;
  const themeSwitchOpt = opt<boolean>(o.themeSwitch, (v) => typeof v === "boolean", "themeSwitch") ?? true;
  const layout = opt<Layout>(o.layout, (v) => v === "grid" || v === "strip", "layout") ?? "grid";
  const seeAllOpt = opt<{ href: string; text?: string | null }>(
    o.seeAll,
    (v) =>
      isObject(v) &&
      isString(v.href) &&
      safeHref(v.href) &&
      (v.text === undefined || v.text === null || isString(v.text)),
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
              (typeof x === "number" &&
                Number.isInteger(x) &&
                x >= (k === "parallel" ? 1 : 0) &&
                x <= (k === "parallel" ? 8 : MAX_CAP))),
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
  const deepLinks = opt<boolean>(o.deepLinks, (v) => typeof v === "boolean", "deepLinks") ?? false;
  const textOpt =
    opt<Partial<Text>>(
      o.text,
      (v) =>
        isObject(v) &&
        Object.entries(v).every(([k, x]) => (TEXT_KEYS as string[]).includes(k) && (x === null || isString(x))),
      "text",
    ) ?? {};
  const text = { ...TEXT_DEFAULTS };
  for (const k of TEXT_KEYS) text[k] = textOpt[k] ?? TEXT_DEFAULTS[k];
  const title = titleOpt === undefined ? text.label : titleOpt;
  const searchOpt =
    opt<boolean | number>(
      o.search,
      (v) => typeof v === "boolean" || (typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= MAX_SIZE),
      "search",
    ) ?? SEARCH_FROM;
  const zoom = opt<boolean>(o.zoom, (v) => typeof v === "boolean", "zoom") ?? true;
  const wrap = opt<boolean>(o.wrap, (v) => typeof v === "boolean", "wrap") ?? true;
  const isKind = (v: unknown) => typeof v === "string" && KINDS.includes(v);
  const isMs = (v: unknown) => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 5000;
  const perDevice = (check: (v: unknown) => boolean) => (v: unknown) =>
    check(v) ||
    (isObject(v) &&
      Object.entries(v).every(([k, x]) => (DEVICES as readonly string[]).includes(k) && (x === null || check(x))));
  const kindOpt = opt<TransitionKind | PerDevice<TransitionKind>>(o.transition, perDevice(isKind), "transition");
  const msOpt = opt<number | PerDevice<number>>(o.transitionDuration, perDevice(isMs), "transitionDuration");
  const pick = <T>(v: T | PerDevice<T> | undefined, d: Device): T | undefined =>
    v !== null && typeof v === "object" ? ((v as PerDevice<T>)[d] ?? undefined) : v;
  const transition = {} as Record<Device, TransitionKind>;
  const transitionDuration = {} as Record<Device, number>;
  for (const d of DEVICES) {
    transition[d] = pick(kindOpt, d) ?? TRANSITION_DEFAULTS[d];
    transitionDuration[d] = pick(msOpt, d) ?? TRANSITION_MS[transition[d]];
  }
  const newOpt =
    opt<boolean | number>(
      o.newBadges,
      (v) => typeof v === "boolean" || (typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= 3650),
      "newBadges",
    ) ?? false;
  const versionsOpt = opt<boolean>(o.versions, (v) => typeof v === "boolean", "versions") ?? false;
  const slugs = new Set<string>();

  const groups: Group[] = [];
  for (const g of manifest.groups) {
    const groupSet = Object.prototype.hasOwnProperty.call(groupsOpt, g.name) ? groupsOpt[g.name] : undefined;
    const shots = g.items.map((item) => {
      const shot = parseShot(item.name, dimensions);
      const values: Record<string, string> = {
        ...shot.values,
        size: sizeOf(shot, sizeValues, item.width, item.height, groupSet?.size ?? undefined),
      };
      return { item, shot: { ...shot, values } };
    });
    // The group's values of each dimension: those its items name, else the dimension's first.
    const named: Record<string, string[]> = {};
    for (const d of dimensions) {
      const keys = d.values.map((v) => v.key).filter((k) => shots.some(({ shot }) => shot.values[d.key] === k));
      named[d.key] = keys.length > 0 ? keys : [d.values[0].key];
    }
    const screens = new Map<string, Map<string, Variant>>();
    const sinces = new Map<string, string>();
    // The snapshot pages of the items with each screen's newest since so far: the first that has one wins a tie.
    const changes = new Map<string, string | null>();
    for (const { item, shot } of shots) {
      const variants = screens.get(shot.key) ?? new Map<string, Variant>();
      screens.set(shot.key, variants);
      // Compared by code point: VisualCI writes every time in the same RFC 3339 form, in UTC.
      const since = typeof item.since === "string" && item.since !== "" ? item.since : null;
      const was = sinces.get(shot.key);
      const snapshot = typeof item.snapshot === "string" && ABSOLUTE.test(item.snapshot) ? item.snapshot : null;
      if (since !== null && (was === undefined || compare(since, was) > 0)) {
        sinces.set(shot.key, since);
        changes.set(shot.key, snapshot);
      } else if (since !== null && since === was && changes.get(shot.key) == null) {
        changes.set(shot.key, snapshot);
      }
      const own = (d: Dimension) => Object.prototype.hasOwnProperty.call(shot.values, d.key);
      for (const values of combinations(dimensions, (d) => (own(d) ? [shot.values[d.key]] : named[d.key]))) {
        const vid = dimensions.map((d) => values[d.key]).join(".");
        const v =
          variants.get(vid) ??
          ({
            values,
            url: "",
            url2x: null,
            width: 0,
            height: 0,
            bytes: null,
            bytes2x: null,
            thumb: null,
            color: null,
            thumbhash: null,
          } as Variant);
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
          const height = scaled
            ? Math.floor((2 * item.height * shot.cssWidth! + item.width) / (2 * item.width))
            : item.height;
          const t = item.thumb;
          const thumb = t ? { url: t.url, width: t.width, height: t.height, bytes: t.bytes ?? null } : null;
          Object.assign(v, {
            url: item.url,
            width,
            height,
            bytes: item.bytes ?? null,
            thumb,
            color: colorOf(item.color),
            thumbhash: thumbhashOf(item.thumbhash),
          });
        }
        variants.set(vid, v);
      }
    }
    const rankOf = (v: Variant) => dimensions.map((d) => d.values.findIndex((x) => x.key === v.values[d.key]));
    const byValues = (a: Variant, b: Variant) => {
      const x = rankOf(a);
      const y = rankOf(b);
      for (let i = 0; i < x.length; i++) if (x[i] !== y[i]) return x[i] - y[i];
      return 0;
    };
    // The screens that have something to show; titles are made from these keys only.
    const kept = Array.from(screens)
      .map(([key, variants]) => ({
        key,
        variants: Array.from(variants.values())
          .filter((v) => v.url !== "")
          .sort(byValues),
      }))
      .filter((sc) => sc.variants.length > 0);
    if (kept.length === 0) continue;
    const values = valuesOf(
      dimensions,
      kept.flatMap((sc) => sc.variants),
    );
    // Every combination a screen should have: the group's values of each "error" dimension, the screen's own of the
    // rest. One theme's picture never stands in for another's.
    for (const sc of kept) {
      const own = valuesOf(dimensions, sc.variants);
      const have = new Set(sc.variants.map((v) => dimensions.map((d) => v.values[d.key]).join(".")));
      for (const combo of combinations(dimensions, (d) => (d.missing === "error" ? values[d.key] : own[d.key]))) {
        const keys = dimensions.map((d) => combo[d.key]);
        if (!have.has(keys.join(".")))
          fail(`gallery screen ${sc.key} in group ${g.name} has no ${keys.join(" ")} screenshot`);
      }
    }
    const prefix = commonFolder(kept.map((sc) => sc.key)).length;
    const rank = rankBy(order);
    const list: Screen[] = kept
      .map(({ key, variants }) => {
        const set = Object.prototype.hasOwnProperty.call(screensOpt, key) ? screensOpt[key] : undefined;
        return {
          key,
          title: set?.title ?? humanize(key.split("/").slice(prefix)),
          caption: set?.caption ?? null,
          since: sinces.get(key) ?? null,
          change: changes.get(key) ?? null,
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
      values,
      screens: list,
    });
  }
  if (groups.length === 0) fail("the gallery manifest has no screenshots to show");
  const screenCount = groups.reduce((n, g) => n + g.screens.length, 0);

  // Named groups first; the rest keep the manifest's order (the sort is stable).
  const groupRank = rankBy(groupOrder);
  groups.sort((a, b) => groupRank(a.name) - groupRank(b.name));

  return {
    layout,
    themeSwitch: layout === "grid" && themeSwitchOpt,
    seeAll: seeAllOpt ? { href: seeAllOpt.href, text: seeAllOpt.text ?? SEE_ALL_TEXT } : null,
    title,
    label: title ?? text.label,
    headingLevel,
    id,
    credit,
    preload,
    deepLinks,
    text,
    search: layout === "grid" && (searchOpt === true || (typeof searchOpt === "number" && screenCount >= searchOpt)),
    zoom,
    wrap,
    transition,
    transitionDuration,
    newBadges: newOpt === false ? null : newOpt === true ? NEW_DAYS : newOpt,
    dimensions: withShapes(dimensions, groups),
    groups,
    versions: versionsOf(manifest, options, versionsOpt && layout === "grid"),
  };
}

/** The Version switch's model: the listed versions, the one shown and Latest's manifest. */
function versionsOf(manifest: Manifest, options: Options, on: boolean): Versions | null {
  const listed = manifest.versions ?? [];
  if (!on || listed.length === 0) return null;
  const list = listed.map((v) => ({ key: v.key, label: v.label, manifest: v.manifest }));
  const key = manifest.version?.key;
  const first = list[0];
  return {
    current: typeof key === "string" && list.some((v) => v.key === key) ? key : "latest",
    latest: first.manifest.slice(0, first.manifest.length - `@${first.key}.json`.length) + ".json",
    options: optionsJson(options),
    list,
  };
}

/** Every combination of one value per dimension, the first dimension varying slowest, each in the order given. */
function combinations(dimensions: Dimension[], valuesFor: (d: Dimension) => string[]): Record<string, string>[] {
  let out: Record<string, string>[] = [{}];
  for (const d of dimensions) out = out.flatMap((c) => valuesFor(d).map((k) => ({ ...c, [d.key]: k })));
  return out;
}

/** The value keys some of `variants` have, per dimension, in each dimension's order. */
function valuesOf(dimensions: Dimension[], variants: Variant[]): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  for (const d of dimensions)
    out[d.key] = d.values.map((v) => v.key).filter((k) => variants.some((v) => v.values[d.key] === k));
  return out;
}

/** Each size value's shape: portrait when more of its variants are taller than wide than aren't. */
function withShapes(dimensions: Dimension[], groups: Group[]): Dimension[] {
  const variants = groups.flatMap((g) => g.screens.flatMap((sc) => sc.variants));
  return dimensions.map((d) =>
    d.key !== "size"
      ? d
      : {
          ...d,
          values: d.values.map((v) => {
            const at = variants.filter((x) => x.values.size === v.key);
            const tall = at.filter((x) => x.height > x.width).length;
            return { ...v, shape: tall > at.length - tall ? "portrait" : "landscape" };
          }),
        },
  );
}

const MISSING: Missing[] = ["error", "hide", "first"];
/** The `dimensions` option's shape (contract/SPEC.md, "Validation"). */
function checkDimensions(list: unknown): boolean {
  if (!Array.isArray(list)) return false;
  const keys = new Set<string>();
  const valueKeys = new Set<string>();
  // Not only digits (a width), and not ending in "2x" (a name's last "2x" marks a high-density copy).
  const valueKey = (k: unknown) =>
    isString(k) && KEY.test(k as string) && !DIGITS.test(k as string) && !/(^|-)2x$/.test(k as string);
  for (const d of list) {
    if (!isObject(d) || !Object.keys(d).every((k) => ["key", "label", "missing", "values"].includes(k))) return false;
    if (!isString(d.key) || !KEY.test(d.key as string) || keys.has(d.key as string)) return false;
    keys.add(d.key as string);
    const builtIn = d.key === "theme" || d.key === "size";
    if (d.label !== undefined && d.label !== null && !isString(d.label)) return false;
    if (d.missing !== undefined && d.missing !== null && !MISSING.includes(d.missing as Missing)) return false;
    if (d.values === undefined || d.values === null) {
      if (!builtIn) return false;
      continue;
    }
    if (!Array.isArray(d.values) || d.values.length === 0) return false;
    for (const v of d.values) {
      if (!isObject(v) || !Object.keys(v).every((k) => ["key", "label", "below"].includes(k))) return false;
      if (!valueKey(v.key) || valueKeys.has(v.key as string)) return false;
      valueKeys.add(v.key as string);
      if (v.label !== undefined && v.label !== null && !isString(v.label)) return false;
      if (v.below !== undefined && v.below !== null && (d.key !== "size" || !isSize(v.below))) return false;
    }
    if (d.key === "size" && !d.values.some((v) => !isObject(v) || v.below === undefined || v.below === null))
      return false;
  }
  // The built-in values a dimension doesn't replace still count.
  for (const d of DEFAULT_DIMENSIONS) {
    if (list.some((x) => isObject(x) && x.key === d.key && Array.isArray(x.values))) continue;
    for (const v of d.values) {
      if (valueKeys.has(v.key)) return false;
      valueKeys.add(v.key);
    }
  }
  return true;
}

/** The `dimensions` option, checked and resolved: the built-in dimensions with its changes, then its own. */
export function dimensionsOption(value: unknown): Dimension[] {
  return resolveDimensions(opt<DimensionOptions[]>(value as DimensionOptions[], checkDimensions, "dimensions"));
}

/** The built-in dimensions with the option's changes, then the option's own. */
function resolveDimensions(list: DimensionOptions[] | undefined): Dimension[] {
  const given = list ?? [];
  const resolve = (d: DimensionOptions, base: Dimension | undefined): Dimension => ({
    key: d.key,
    label: d.label ?? base?.label ?? d.key,
    missing: d.missing ?? base?.missing ?? "first",
    values: d.values
      ? d.values.map((v) => ({ key: v.key, label: v.label ?? v.key, below: v.below ?? null, shape: null }))
      : base!.values.map((v) => ({ ...v })),
  });
  const out = DEFAULT_DIMENSIONS.map((base) => {
    const d = given.find((x) => x.key === base.key);
    return d ? resolve(d, base) : { ...base, values: base.values.map((v) => ({ ...v })) };
  });
  for (const d of given) if (!DEFAULT_DIMENSIONS.some((base) => base.key === d.key)) out.push(resolve(d, undefined));
  return out;
}
