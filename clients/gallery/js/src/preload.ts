// Predictive preloading (contract/SPEC.md, "Preloading"): once the page has loaded, the gallery fetches the images a
// reader is likely to look at next, in idle time, a few at a time, so a tab or the full-size view shows at once.
//
// The order and the limits are pure logic (plan, tabItems, neighbours), and so is the queue (Preloader), which takes
// its loader, idle callback and timing source from outside, so tests drive every case without a browser.

import { PRELOAD_DEFAULTS, type Theme } from "./model.js";

/** A card's image for its tab's values: the thumbnail's URL and its full-size (2x) copy, if any. */
export interface PlanImage {
  url: string;
  full: string | null;
  width: number;
  height: number;
  /** Bytes of `url` and of `full`: the manifest's where it gives them, else estimateBytes. */
  bytes: number;
  fullBytes: number;
}
/** A card's images for its tab's values, one per theme it has, by theme key. */
export type PlanCard = Record<string, PlanImage>;
export interface PlanTab {
  cards: PlanCard[];
  /** How many of its cards are above the fold (measured for the shown tab, estimated for the rest). */
  fold: number;
}

export interface Item {
  url: string;
  /** An estimate when the size isn't known: see estimateBytes. */
  bytes: number;
  /** Loads whatever the caps say: above the fold, or something the reader did. */
  always: boolean;
}

export interface Caps {
  /** Above-the-fold thumbnails of the shown tab, which always load. */
  fold: number;
  /** Everything else: at most this many images… */
  count: number;
  /** …and this many bytes. */
  bytes: number;
  /** Requests at once. */
  parallel: number;
}

export const DEFAULT_CAPS: Caps = { ...PRELOAD_DEFAULTS };

/** What a slow connection allows: the shown tab's thumbnails, two at a time. */
export const SLOW_PARALLEL = 2;

/** The manifest gives no file sizes. VisualCI's PNG screenshots average about 0.08 bytes a pixel (measured on two
 * real galleries, 0.02 to 0.2); 0.1 errs on the side of preloading less. */
export function estimateBytes(width: number, height: number): number {
  return Math.round(width * height * 0.1);
}

export type Mode = "full" | "light";

export interface PlanInput {
  tabs: PlanTab[];
  current: number;
  theme: Theme;
  /** Every theme the gallery has, in order (default light, dark): after the shown one, the rest in this order. */
  themes?: Theme[];
  caps: Caps;
  /** "light": the shown tab's thumbnails only (Save-Data, a slow connection). */
  mode: Mode;
  /** Whether the full-size view uses the 2x copies (a high-density screen). */
  hiDpi: boolean;
  /** Already loaded: left out, so they cost nothing against the caps. */
  done?: Set<string>;
  /** Images and bytes the background has already loaded past the fold: the caps hold for the whole page view, not
   * for each plan. */
  spent?: { count: number; bytes: number };
}

function thumb(img: PlanImage, always: boolean): Item {
  return { url: img.url, bytes: img.bytes, always };
}

/** The full-size view's image for a card (`full`: the original behind a thumbnail, or the 2x copy on a high-density
 * screen), else the card's own image, already loaded, so it costs nothing. hiDpi is decided when `full` is chosen. */
function fullOf(img: PlanImage, _hiDpi: boolean): Item {
  return img.full ? { url: img.full, bytes: img.fullBytes, always: false } : thumb(img, false);
}

/** The other tabs, from the one after the shown tab, left to right, wrapping round. */
function othersFrom(tabs: PlanTab[], current: number): number[] {
  const out: number[] = [];
  for (let i = 1; i < tabs.length; i++) out.push((current + i) % tabs.length);
  return out;
}

/** The cards in preloading order for one theme: the shown tab's fold, its rest, the fold of every other tab, then the
 * rest of each other tab. Each entry says whether it's the shown tab's fold. */
function order(tabs: PlanTab[], current: number): { card: PlanCard; fold: boolean }[] {
  const shown = tabs[current];
  if (!shown) return [];
  const rest = othersFrom(tabs, current);
  const out: { card: PlanCard; fold: boolean }[] = [];
  shown.cards.forEach((card, i) => {
    if (i < shown.fold) out.push({ card, fold: true });
  });
  shown.cards.forEach((card, i) => {
    if (i >= shown.fold) out.push({ card, fold: false });
  });
  for (const t of rest) tabs[t].cards.slice(0, tabs[t].fold).forEach((card) => out.push({ card, fold: false }));
  for (const t of rest) tabs[t].cards.slice(tabs[t].fold).forEach((card) => out.push({ card, fold: false }));
  return out;
}

/** The background queue: thumbnails in the shown theme, then each other theme, then the full-size images, each in the
 * order above, within the caps. The same image twice (a screen shown the same in two themes) is queued once. A card
 * with no image in a theme (it shows its own first) is skipped there. */
export function plan(input: PlanInput): Item[] {
  const { tabs, current, theme, caps, mode, hiDpi } = input;
  const seq = order(tabs, current);
  const candidates: Item[] = [];
  if (mode === "light") {
    const shown = tabs[current];
    if (shown) shown.cards.forEach((card, i) => card[theme] && candidates.push(thumb(card[theme], i < shown.fold)));
  } else {
    const rest = (input.themes ?? ["light", "dark"]).filter((t) => t !== theme);
    for (const s of seq) if (s.card[theme]) candidates.push(thumb(s.card[theme], s.fold));
    for (const t of rest) for (const s of seq) if (s.card[t]) candidates.push(thumb(s.card[t], false));
    for (const t of [theme].concat(rest)) for (const s of seq) if (s.card[t]) candidates.push(fullOf(s.card[t], hiDpi));
  }
  const spent = input.spent ?? { count: 0, bytes: 0 };
  const left = { ...caps, count: caps.count - spent.count, bytes: caps.bytes - spent.bytes };
  const done = input.done;
  return capped(done ? candidates.filter((c) => !done.has(c.url)) : candidates, left);
}

/** Drops repeats, keeps up to caps.fold of the always items and stops at the first other item past the count or
 * bytes cap, so what loads is a prefix of the order. */
function capped(items: Item[], caps: Caps): Item[] {
  const seen = new Set<string>();
  const out: Item[] = [];
  let always = 0;
  let count = 0;
  let bytes = 0;
  for (const item of items) {
    if (seen.has(item.url)) continue;
    seen.add(item.url);
    if (item.always && always < caps.fold) {
      always++;
      out.push(item);
      continue;
    }
    const it = { ...item, always: false };
    if (count + 1 > caps.count || bytes + it.bytes > caps.bytes) break;
    count++;
    bytes += it.bytes;
    out.push(it);
  }
  return out;
}

/** A tab the reader opened: its fold, then the rest of it, in the shown theme. Uncapped: the reader asked for it. */
export function tabItems(tab: PlanTab, theme: Theme, foldOnly = false): Item[] {
  const cards = foldOnly ? tab.cards.slice(0, tab.fold) : tab.cards;
  return cards.filter((c) => c[theme]).map((c) => thumb(c[theme], true));
}

/** In the full-size view at card `i`: the next one, the one after, the previous one, the one before that. */
export function neighbours(cards: PlanCard[], i: number, theme: Theme, hiDpi: boolean): Item[] {
  const n = cards.length;
  if (n < 2) return [];
  const seen = new Set<number>([i]);
  const out: Item[] = [];
  for (const by of [1, 2, -1, -2]) {
    const j = (((i + by) % n) + n) % n;
    if (seen.has(j)) continue;
    seen.add(j);
    if (cards[j][theme]) out.push({ ...fullOf(cards[j][theme], hiDpi), always: true });
  }
  return out;
}

// --- The queue ---

export interface Request {
  /** Resolves when the image has loaded (true) or failed (false). Never rejects. */
  done: Promise<boolean>;
  cancel(): void;
}

/** Start and end of a finished request, in milliseconds, and its size in bytes when the browser can say (a
 * cross-origin image without Timing-Allow-Origin can't). */
export interface Timing {
  start: number;
  end: number;
  bytes: number | null;
}

export interface Env {
  load(url: string, high: boolean): Request;
  /** Runs `fn` when the browser is idle. */
  idle(fn: () => void): void;
  /** The finished request's timing, if the browser recorded it. */
  timing(url: string): Timing | null;
  /** Runs `fn` after `ms` milliseconds. */
  later(fn: () => void, ms: number): void;
}

/** After a slow verdict with nothing left to load, the preloader tries the full plan again after this long, doubling
 * each time the rate is still slow. */
export const RECHECK_MS = 15_000;

/** Bytes a second below which the connection counts as slow: 125 KB/s, 1 Mbit/s. */
export const SLOW_RATE = 125_000;
/** Finished requests a rate is measured over, the latest ones. */
export const RATE_WINDOW = 6;
/** Requests shorter than this came from the cache and say nothing about the connection. */
const CACHED_MS = 8;

interface Running {
  item: Item;
  high: boolean;
  front: boolean;
  req: Request;
}

export class Preloader {
  private queue: Item[] = [];
  private front: { item: Item; high: boolean }[] = [];
  private running = new Map<string, Running>();
  private finished = new Set<string>();
  private samples: { start: number; end: number; bytes: number }[] = [];
  private stopped = false;
  private pumping = false;
  private recheck = RECHECK_MS;
  private rechecking = false;
  /** Background images loaded past the fold, against the caps. */
  readonly spent = { count: 0, bytes: 0 };
  /** Set by a slow measured rate, cleared by a fast one. */
  slow = false;

  constructor(
    private env: Env,
    private caps: Caps,
    /** Called when the measured rate crosses SLOW_RATE, so the owner can plan again in the other mode. */
    private onSpeed: (slow: boolean) => void = () => {},
  ) {}

  /** Replaces the background queue. Background requests still running that the new plan doesn't want are dropped. */
  setPlan(items: Item[]) {
    this.queue = items.slice();
    const wanted = new Set(items.map((i) => i.url));
    for (const r of this.running.values()) if (!r.front && !wanted.has(r.item.url)) this.drop(r);
    this.schedule();
    this.maybeRecheck();
  }

  /** Puts what the reader did (or is about to do) ahead of everything, replacing the last jump. To make room, the
   * background requests running are dropped first, then the old jump's. */
  jump(items: Item[], high: boolean) {
    this.front = items.filter((i) => !this.finished.has(i.url)).map((item) => ({ item, high }));
    const wanted = new Set(this.front.map((f) => f.item.url));
    const waiting = this.front.filter((f) => !this.running.has(f.item.url)).length;
    let free = this.parallel() - this.running.size;
    const victims = Array.from(this.running.values())
      .filter((r) => !wanted.has(r.item.url))
      .sort((a, b) => Number(a.front) - Number(b.front));
    const back: Item[] = [];
    for (const r of victims) {
      if (free >= waiting) break;
      this.drop(r);
      // Dropped only to make room: a background image goes back to the head of the queue, in its order.
      if (!r.front) back.push(r.item);
      free++;
    }
    this.queue = back.concat(this.queue);
    this.pump();
  }

  /** Adds a likely next step (a tab the pointer is over) after the current jump, without dropping anything. */
  hint(items: Item[]) {
    const queued = new Set(this.front.map((f) => f.item.url));
    for (const item of items) {
      if (!this.finished.has(item.url) && !queued.has(item.url)) this.front.push({ item, high: false });
    }
    this.pump();
  }

  /** Every URL loaded so far. */
  loaded(): Set<string> {
    return new Set(this.finished);
  }

  has(url: string): boolean {
    return this.finished.has(url);
  }

  /** What's running, for tests. */
  inFlight(): string[] {
    return Array.from(this.running.keys());
  }

  stop() {
    this.stopped = true;
    for (const r of this.running.values()) r.req.cancel();
    this.running.clear();
    this.queue = [];
    this.front = [];
  }

  private parallel(): number {
    return this.slow ? Math.min(SLOW_PARALLEL, this.caps.parallel) : this.caps.parallel;
  }

  private drop(r: Running) {
    r.req.cancel();
    this.running.delete(r.item.url);
  }

  /** The background waits for idle time; a jump starts at once. */
  private schedule() {
    if (this.pumping || this.stopped) return;
    this.pumping = true;
    this.env.idle(() => {
      this.pumping = false;
      this.pump();
    });
  }

  private next(): { item: Item; high: boolean; front: boolean } | null {
    while (this.front.length) {
      const f = this.front.shift()!;
      if (!this.finished.has(f.item.url) && !this.running.has(f.item.url)) return { ...f, front: true };
    }
    while (this.queue.length) {
      const item = this.queue.shift()!;
      if (!this.finished.has(item.url) && !this.running.has(item.url)) return { item, high: false, front: false };
    }
    return null;
  }

  private pump() {
    while (!this.stopped && this.running.size < this.parallel()) {
      const n = this.next();
      if (!n) return;
      const req = this.env.load(n.item.url, n.high);
      const r: Running = { item: n.item, high: n.high, front: n.front, req };
      this.running.set(n.item.url, r);
      req.done.then((ok) => {
        if (this.running.get(n.item.url) !== r) return; // dropped
        this.running.delete(n.item.url);
        this.finished.add(n.item.url);
        if (!n.front && !n.item.always) {
          this.spent.count++;
          this.spent.bytes += n.item.bytes;
        }
        if (ok) this.measure(n.item);
        if (this.front.length) this.pump();
        else this.schedule();
        this.maybeRecheck();
      });
    }
  }

  /** The rate over the latest finished requests: their bytes over the time from the first start to the last end, so
   * requests running side by side count once. Cached ones are left out. */
  private measure(item: Item) {
    const t = this.env.timing(item.url);
    if (!t || t.end - t.start < CACHED_MS) return;
    this.samples.push({ start: t.start, end: t.end, bytes: t.bytes ?? item.bytes });
    if (this.samples.length > RATE_WINDOW) this.samples.shift();
    if (this.samples.length < Math.min(3, RATE_WINDOW)) return;
    const start = this.samples.reduce((min, s) => Math.min(min, s.start), Infinity);
    const end = this.samples.reduce((max, s) => Math.max(max, s.end), -Infinity);
    const bytes = this.samples.reduce((sum, s) => sum + s.bytes, 0);
    const slow = bytes / ((end - start) / 1000) < SLOW_RATE;
    if (slow !== this.slow) this.flip(slow);
    else if (!slow) this.recheck = RECHECK_MS;
  }

  /** A new verdict starts a new window, so old samples never decide the next one. */
  private flip(slow: boolean) {
    this.slow = slow;
    this.samples = [];
    this.onSpeed(slow);
  }

  /** Slow, with nothing left to load: nothing new gets measured, so after a while try the full plan again. If the
   * rate is still slow the next samples say so, and the wait doubles. */
  private maybeRecheck() {
    if (!this.slow || this.rechecking || this.stopped || this.running.size || this.front.length || this.queue.length)
      return;
    this.rechecking = true;
    const wait = this.recheck;
    this.recheck *= 2;
    this.env.later(() => {
      this.rechecking = false;
      if (this.stopped || !this.slow) return;
      this.flip(false);
    }, wait);
  }
}
