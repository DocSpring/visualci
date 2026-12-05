// Predictive preloading as pure logic (src/preload.ts): the order, the caps, the reader's jumps, and the queue with a
// stub loader, idle callback and timing source.
import { describe, expect, it } from "vitest";
import {
  DEFAULT_CAPS,
  Preloader,
  SLOW_PARALLEL,
  neighbours,
  plan,
  tabItems,
  type Caps,
  type Env,
  type PlanCard,
  type PlanTab,
  type Timing,
} from "../src/preload.js";

/** A card whose URLs say where they come from: `<tab>/<n>-<theme>` and `<tab>/<n>-<theme>-full`. */
function card(tab: string, n: number, opts: { full?: boolean; same?: boolean; bytes?: number } = {}): PlanCard {
  const img = (theme: string) => ({
    url: `${tab}/${n}-${opts.same ? "both" : theme}`,
    full: opts.full ? `${tab}/${n}-${opts.same ? "both" : theme}-full` : null,
    width: 100,
    height: 100,
    bytes: opts.bytes ?? 1000,
    fullBytes: (opts.bytes ?? 1000) * 4,
  });
  return { light: img("light"), dark: img("dark") };
}
function tab(name: string, count: number, fold: number, opts?: Parameters<typeof card>[2]): PlanTab {
  return { cards: Array.from({ length: count }, (_, i) => card(name, i + 1, opts)), fold };
}
const urls = (items: { url: string }[]) => items.map((i) => i.url);
const caps = (c: Partial<Caps> = {}): Caps => ({ ...DEFAULT_CAPS, ...c });

describe("plan", () => {
  const tabs = [tab("web", 4, 2, { full: true }), tab("phone", 3, 1, { full: true }), tab("mac", 2, 1, { full: true })];

  it("orders thumbnails before full-size images, the shown theme before the other, the shown tab first", () => {
    const order = urls(plan({ tabs, current: 0, theme: "light", caps: caps(), mode: "full", hiDpi: true }));
    expect(order).toEqual([
      // 1. the shown tab's fold, 2. its rest
      "web/1-light",
      "web/2-light",
      "web/3-light",
      "web/4-light",
      // 3. every other tab's fold, from the next one on
      "phone/1-light",
      "mac/1-light",
      // 4. the rest of each other tab, one at a time
      "phone/2-light",
      "phone/3-light",
      "mac/2-light",
      // 5. the other theme, in the same order
      "web/1-dark",
      "web/2-dark",
      "web/3-dark",
      "web/4-dark",
      "phone/1-dark",
      "mac/1-dark",
      "phone/2-dark",
      "phone/3-dark",
      "mac/2-dark",
      // 6. full-size images, in the same order
      "web/1-light-full",
      "web/2-light-full",
      "web/3-light-full",
      "web/4-light-full",
      "phone/1-light-full",
      "mac/1-light-full",
      "phone/2-light-full",
      "phone/3-light-full",
      "mac/2-light-full",
      "web/1-dark-full",
      "web/2-dark-full",
      "web/3-dark-full",
      "web/4-dark-full",
      "phone/1-dark-full",
      "mac/1-dark-full",
      "phone/2-dark-full",
      "phone/3-dark-full",
      "mac/2-dark-full",
    ]);
  });

  it("starts from the shown tab and wraps round for the others", () => {
    const order = urls(plan({ tabs, current: 1, theme: "dark", caps: caps(), mode: "full", hiDpi: false }));
    expect(order.slice(0, 9)).toEqual([
      "phone/1-dark",
      "phone/2-dark",
      "phone/3-dark",
      "mac/1-dark",
      "web/1-dark",
      "web/2-dark",
      "mac/2-dark",
      "web/3-dark",
      "web/4-dark",
    ]);
  });

  it("queues an image shown in both themes once, and no full-size image where the card's image is the full one", () => {
    const order = urls(
      plan({
        tabs: [tab("web", 2, 1, { same: true })],
        current: 0,
        theme: "light",
        caps: caps(),
        mode: "full",
        hiDpi: false,
      }),
    );
    expect(order).toEqual(["web/1-both", "web/2-both"]);
  });

  it("marks the shown tab's fold as always loading, and nothing else", () => {
    const items = plan({ tabs, current: 0, theme: "light", caps: caps(), mode: "full", hiDpi: false });
    expect(items.filter((i) => i.always).map((i) => i.url)).toEqual(["web/1-light", "web/2-light"]);
  });

  it("stops at the count cap, past the fold", () => {
    const items = plan({ tabs, current: 0, theme: "light", caps: caps({ count: 3 }), mode: "full", hiDpi: false });
    expect(urls(items)).toEqual(["web/1-light", "web/2-light", "web/3-light", "web/4-light", "phone/1-light"]);
  });

  it("stops at the bytes cap, by each image's bytes", () => {
    const big = [tab("web", 2, 0, { bytes: 1000 }), tab("phone", 5, 0, { bytes: 3000 })];
    const items = plan({
      tabs: big,
      current: 0,
      theme: "light",
      caps: caps({ bytes: 8000 }),
      mode: "full",
      hiDpi: false,
    });
    expect(urls(items)).toEqual(["web/1-light", "web/2-light", "phone/1-light", "phone/2-light"]);
  });

  it("caps the always-loading fold at caps.fold, and the rest of it counts against the other caps", () => {
    const items = plan({
      tabs: [tab("web", 10, 10)],
      current: 0,
      theme: "light",
      caps: caps({ fold: 3, count: 2 }),
      mode: "full",
      hiDpi: false,
    });
    expect(urls(items)).toEqual(["web/1-light", "web/2-light", "web/3-light", "web/4-light", "web/5-light"]);
    expect(items.map((i) => i.always)).toEqual([true, true, true, false, false]);
  });

  it("in light mode (Save-Data, a slow connection) takes only the shown tab's thumbnails", () => {
    const items = plan({ tabs, current: 1, theme: "light", caps: caps(), mode: "light", hiDpi: true });
    expect(urls(items)).toEqual(["phone/1-light", "phone/2-light", "phone/3-light"]);
    expect(items.map((i) => i.always)).toEqual([true, false, false]);
  });

  it("is empty for a gallery with no tabs", () => {
    expect(plan({ tabs: [], current: 0, theme: "light", caps: caps(), mode: "full", hiDpi: false })).toEqual([]);
  });
});

describe("jumps", () => {
  it("a tab the reader opens: its fold, then the rest, all of it, whatever the caps", () => {
    const items = tabItems(tab("phone", 4, 2), "dark");
    expect(urls(items)).toEqual(["phone/1-dark", "phone/2-dark", "phone/3-dark", "phone/4-dark"]);
    expect(items.every((i) => i.always)).toBe(true);
  });

  it("hovering a tab: only its fold", () => {
    expect(urls(tabItems(tab("phone", 4, 2), "light", true))).toEqual(["phone/1-light", "phone/2-light"]);
  });

  it("the full-size view: next, the one after, previous, the one before, wrapping round", () => {
    const cards = tab("web", 6, 0, { full: true }).cards;
    expect(urls(neighbours(cards, 0, "light", true))).toEqual([
      "web/2-light-full",
      "web/3-light-full",
      "web/6-light-full",
      "web/5-light-full",
    ]);
    expect(urls(neighbours(cards, 3, "dark", true))).toEqual([
      "web/5-dark-full",
      "web/6-dark-full",
      "web/3-dark-full",
      "web/2-dark-full",
    ]);
  });

  it("the full-size view with few screens: each neighbour once, never the shown one", () => {
    const cards = tab("web", 3, 0).cards;
    expect(urls(neighbours(cards, 0, "light", false))).toEqual(["web/2-light", "web/3-light"]);
    expect(neighbours(cards.slice(0, 1), 0, "light", false)).toEqual([]);
  });
});

/** A loader whose requests finish when the test says, an idle callback the test runs, and timings it sets. */
function stub() {
  const pending = new Map<string, { resolve: (ok: boolean) => void; high: boolean }>();
  const started: string[] = [];
  const cancelled: string[] = [];
  const timings = new Map<string, Timing>();
  let idle: (() => void)[] = [];
  const timers: { fn: () => void; ms: number }[] = [];
  const env: Env = {
    load(url, high) {
      started.push(url);
      let resolve: (ok: boolean) => void = () => {};
      const done = new Promise<boolean>((r) => (resolve = r));
      pending.set(url, { resolve, high });
      return {
        done,
        cancel() {
          cancelled.push(url);
          pending.delete(url);
          resolve(false);
        },
      };
    },
    idle(fn) {
      idle.push(fn);
    },
    timing: (url) => timings.get(url) ?? null,
    later(fn, ms) {
      timers.push({ fn, ms });
    },
  };
  return {
    env,
    timers,
    started,
    cancelled,
    timings,
    pending,
    runIdle() {
      const fns = idle;
      idle = [];
      fns.forEach((f) => f());
    },
    async finish(url: string, ok = true) {
      pending.get(url)!.resolve(ok);
      pending.delete(url);
      await Promise.resolve();
      await Promise.resolve();
    },
  };
}
const items = (...names: string[]) => names.map((url) => ({ url, bytes: 50_000, always: false }));

describe("Preloader", () => {
  it("waits for idle time, then runs at most caps.parallel requests at low priority", async () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.setPlan(items("a", "b", "c", "d"));
    expect(s.started).toEqual([]);
    s.runIdle();
    expect(s.started).toEqual(["a", "b"]);
    expect([...s.pending.values()].every((r) => !r.high)).toBe(true);
    await s.finish("a");
    s.runIdle();
    expect(s.started).toEqual(["a", "b", "c"]);
  });

  it("a jump starts at once, at high priority, dropping background requests to make room", async () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.setPlan(items("a", "b", "c"));
    s.runIdle();
    p.jump(items("x", "y"), true);
    expect(s.cancelled).toEqual(["a", "b"]);
    expect(s.started).toEqual(["a", "b", "x", "y"]);
    expect(s.pending.get("x")!.high).toBe(true);
    // The dropped ones go back to the head of the queue: they come next.
    await s.finish("x");
    await s.finish("y");
    s.runIdle();
    expect(s.started.slice(4)).toEqual(["a", "b"]);
  });

  it("a new jump replaces the old one: its requests that are no longer wanted are dropped", () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.jump(items("n1", "n2", "n3"), false);
    expect(s.started).toEqual(["n1", "n2"]);
    p.jump(items("m1", "m2"), false);
    expect(s.cancelled).toEqual(["n1", "n2"]);
    expect(s.started).toEqual(["n1", "n2", "m1", "m2"]);
  });

  it("a new plan drops the background requests it no longer wants, and never loads anything twice", async () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.setPlan(items("a", "b", "c"));
    s.runIdle();
    await s.finish("a");
    p.setPlan(items("a", "c", "d"));
    expect(s.cancelled).toEqual(["b"]);
    s.runIdle();
    expect(s.started).toEqual(["a", "b", "c", "d"]);
    expect(p.has("a")).toBe(true);
  });

  it("measures its own requests: a slow rate drops to fewer at once and tells its owner, a fast one restores them", async () => {
    const s = stub();
    const changes: boolean[] = [];
    const p = new Preloader(s.env, caps({ parallel: 4 }), (slow) => changes.push(slow));
    p.setPlan(items(...Array.from({ length: 20 }, (_, i) => `i${i}`)));
    s.runIdle();
    // Three requests of 50 KB over a second each, side by side: 150 KB/s... then two more over 1.5 s: slow.
    s.timings.set("i0", { start: 0, end: 1000, bytes: 20_000 });
    s.timings.set("i1", { start: 0, end: 1000, bytes: 20_000 });
    s.timings.set("i2", { start: 0, end: 1500, bytes: 20_000 });
    await s.finish("i0");
    await s.finish("i1");
    expect(changes).toEqual([]); // two samples aren't enough to judge
    await s.finish("i2");
    expect(changes).toEqual([true]); // 60 KB in 1.5 s
    expect(p.slow).toBe(true);
    // The queue refills only up to SLOW_PARALLEL now.
    s.runIdle();
    expect(p.inFlight().length).toBe(SLOW_PARALLEL);
    // Faster requests push the slow ones out of the window.
    for (const name of ["i3", "i4", "i5", "i6", "i7", "i8"]) {
      if (!s.pending.has(name)) s.runIdle();
      s.timings.set(name, { start: 2000, end: 2100, bytes: 200_000 });
      await s.finish(name);
    }
    expect(changes).toEqual([true, false]);
    expect(p.slow).toBe(false);
  });

  it("estimates bytes when the browser can't say (a cross-origin image), and ignores cached responses", async () => {
    const s = stub();
    const changes: boolean[] = [];
    const p = new Preloader(s.env, caps({ parallel: 3 }), (slow) => changes.push(slow));
    p.setPlan(items("a", "b", "c", "d"));
    s.runIdle();
    s.timings.set("a", { start: 0, end: 2, bytes: null }); // from the cache
    s.timings.set("b", { start: 0, end: 2000, bytes: null }); // 50 KB estimated, over 2 s
    s.timings.set("c", { start: 0, end: 2000, bytes: null });
    await s.finish("a");
    await s.finish("b");
    await s.finish("c");
    expect(changes).toEqual([]); // only two real samples
    s.runIdle();
    s.timings.set("d", { start: 0, end: 2000, bytes: null });
    await s.finish("d");
    expect(changes).toEqual([true]); // 150 KB in 2 s: 75 KB/s
    expect(p.slow).toBe(true);
  });

  it("a failed image counts as done and isn't retried", async () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 1 }));
    p.setPlan(items("a", "b"));
    s.runIdle();
    await s.finish("a", false);
    s.runIdle();
    p.setPlan(items("a", "b"));
    s.runIdle();
    expect(s.started).toEqual(["a", "b"]);
  });

  it("stop cancels everything and starts nothing more", () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.setPlan(items("a", "b", "c"));
    s.runIdle();
    p.stop();
    expect(s.cancelled).toEqual(["a", "b"]);
    p.jump(items("x"), true);
    s.runIdle();
    expect(s.started).toEqual(["a", "b"]);
  });

  it("a hint (a tab the pointer is over) queues after the current jump and drops nothing", () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 2 }));
    p.jump(items("t1", "t2", "t3"), true);
    p.hint(items("h1", "t3"));
    expect(s.cancelled).toEqual([]);
    expect(s.started).toEqual(["t1", "t2"]);
    return s.finish("t1").then(() => {
      expect(s.started).toEqual(["t1", "t2", "t3"]);
    });
  });

  it("counts what the background loaded against the caps for the whole page view", async () => {
    const s = stub();
    const p = new Preloader(s.env, caps({ parallel: 1 }));
    p.setPlan([{ url: "f", bytes: 10, always: true }, ...items("a", "b")]);
    s.runIdle();
    await s.finish("f");
    s.runIdle();
    await s.finish("a");
    expect(p.spent).toEqual({ count: 1, bytes: 50_000 });
    // The next plan leaves out what's loaded and has one image left under a count cap of 2.
    const next = plan({
      tabs: [tab("web", 5, 0)],
      current: 0,
      theme: "light",
      caps: caps({ count: 2 }),
      mode: "full",
      hiDpi: false,
      done: new Set(["web/1-light"]),
      spent: p.spent,
    });
    expect(urls(next)).toEqual(["web/2-light"]);
  });

  it("slow with nothing left to load: tries the full plan again later, waiting longer each time it's still slow", async () => {
    const s = stub();
    const changes: boolean[] = [];
    const p = new Preloader(s.env, caps({ parallel: 3 }), (slow) => changes.push(slow));
    p.setPlan(items("a", "b", "c"));
    s.runIdle();
    for (const u of ["a", "b", "c"]) s.timings.set(u, { start: 0, end: 4000, bytes: 50_000 });
    await s.finish("a");
    await s.finish("b");
    await s.finish("c");
    expect(changes).toEqual([true]);
    p.setPlan([]); // the owner plans again in light mode: nothing left
    expect(s.timers.map((t) => t.ms)).toEqual([15_000]);
    s.timers.shift()!.fn();
    expect(changes).toEqual([true, false]); // the owner plans the full queue again; its samples decide
    expect(p.slow).toBe(false);
    p.setPlan(items("d", "e", "f"));
    s.runIdle();
    for (const u of ["d", "e", "f"]) s.timings.set(u, { start: 5000, end: 9000, bytes: 50_000 });
    await s.finish("d");
    await s.finish("e");
    await s.finish("f");
    expect(changes).toEqual([true, false, true]);
    p.setPlan([]);
    expect(s.timers.map((t) => t.ms)).toEqual([30_000]);
  });
});
