// @vitest-environment jsdom
// The full-size view's stepping: previous and next at the ends and with one screen, the swap that waits for the next
// picture to decode, quick taps on its buttons, and the swipe (transition.ts). The rest is in hydrate.test.ts.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hydrate } from "../src/index.js";

const fixtures = join(import.meta.dirname, "../../contract/fixtures");
const golden = (name: string) => readFileSync(join(fixtures, name, "gallery.html"), "utf8");

let media: Record<string, boolean> = {};
beforeEach(() => {
  media = {};
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: !!media[q],
    media: q,
    addEventListener() {},
    removeEventListener() {},
  }));
  // jsdom has <dialog> but not its modal methods.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    if (!this.open) return;
    this.removeAttribute("open");
    this.dispatchEvent(new Event("close"));
  };
  document.documentElement.removeAttribute("data-theme");
});
afterEach(() => {
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

function page(name: string) {
  document.body.innerHTML = `<main>${golden(name)}</main>`;
  return hydrate(document.querySelector("main")!);
}
const q = <T extends Element = HTMLElement>(s: string) => document.querySelector<T>(s)!;
const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];
const click = (el: Element, init: MouseEventInit = {}) =>
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ...init }));
const key = (el: Element, k: string) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));

describe("stepping in the full-size view", () => {
  it("hides previous and next when the tab has one screen", () => {
    page("visualci");
    click(qa('[role="tab"]')[1]);
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const steps = qa(".vg-box [data-vg-step]") as HTMLButtonElement[];
    expect(steps.map((b) => b.hidden)).toEqual([true, true]);
    const title = q(".vg-box-title").textContent;
    key(q(".vg-box-view"), "ArrowRight");
    expect(q(".vg-box-title").textContent).toBe(title);
    // A tab with several: both show, and go round.
    click(q("[data-vg-close]"));
    click(qa('[role="tab"]')[0]);
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    expect(steps.map((b) => [b.hidden, b.disabled])).toEqual([
      [false, false],
      [false, false],
    ]);
    const first = q(".vg-box-title").textContent;
    click(q('.vg-box [data-vg-step="-1"]'));
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe(first);
  });

  it("keeps the shown picture until the next has decoded, then swaps it in: the view is never empty", async () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const view = q(".vg-box-view");
    const first = view.querySelector("img")!;
    // Images that are still loading, decoded when the test says.
    let decoded: () => void = () => {};
    const proto = HTMLImageElement.prototype as unknown as Record<string, unknown>;
    const complete = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "complete");
    Object.defineProperty(HTMLImageElement.prototype, "complete", { configurable: true, get: () => false });
    proto.decode = () => new Promise<void>((r) => (decoded = r));
    vi.useFakeTimers();
    try {
      click(q('.vg-box [data-vg-step="1"]'));
      expect(view.querySelector("img")).toBe(first);
      vi.advanceTimersByTime(200);
      expect(view.hasAttribute("data-vg-loading")).toBe(true);
      decoded();
      await vi.runAllTimersAsync();
      expect(view.querySelector("img")).not.toBe(first);
      expect(view.querySelectorAll("img").length).toBe(1);
      expect(view.hasAttribute("data-vg-loading")).toBe(false);
    } finally {
      vi.useRealTimers();
      delete proto.decode;
      if (complete) Object.defineProperty(HTMLImageElement.prototype, "complete", complete);
    }
  });

  it("a quick second tap on the view's buttons steps again instead of zooming the page", () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const next = q('.vg-box [data-vg-step="1"]');
    const titles = [q(".vg-box-title").textContent];
    const tapEnd = (at: number) => {
      const e = new Event("touchend", { bubbles: true, cancelable: true });
      Object.defineProperty(e, "touches", { value: [] });
      Object.defineProperty(e, "timeStamp", { value: at });
      next.dispatchEvent(e);
      return e;
    };
    // The first tap is the browser's: its click follows.
    expect(tapEnd(1000).defaultPrevented).toBe(false);
    click(next);
    titles.push(q(".vg-box-title").textContent);
    // The second, 200 ms later: cancelled (no zoom, no click from the browser) and clicked here.
    expect(tapEnd(1200).defaultPrevented).toBe(true);
    titles.push(q(".vg-box-title").textContent);
    expect(new Set(titles).size).toBe(3);
  });

  describe("the swipe", () => {
    /** Opens the first screen in a 400 px wide view, and returns a one-finger touch at x (y 200) at a time. */
    const open = (name = "visualci") => {
      page(name);
      click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
      const view = q(".vg-box-view");
      Object.defineProperty(view, "clientWidth", { configurable: true, value: 400 });
      Object.defineProperty(view, "clientHeight", { configurable: true, value: 700 });
      const finger = (type: string, x: number | null, at: number, y = 200) => {
        const e = new Event(type, { bubbles: true, cancelable: true });
        const t = { clientX: x, clientY: y, target: view };
        Object.defineProperty(e, "touches", { value: type === "touchend" || x === null ? [] : [t] });
        Object.defineProperty(e, "changedTouches", { value: [t] });
        Object.defineProperty(e, "timeStamp", { value: at });
        view.dispatchEvent(e);
        return e;
      };
      return { view, finger, title: () => q(".vg-box-title").textContent };
    };
    const shown = (view: HTMLElement) => view.querySelector<HTMLElement>(":scope > img")!;

    it("moves the picture with the finger, its neighbour coming in beside it", () => {
      const { view, finger } = open();
      finger("touchstart", 300, 0);
      expect(finger("touchmove", 240, 100).defaultPrevented).toBe(true);
      expect(shown(view).style.transform).toBe("translateX(-60px)");
      const pane = q(".vg-box-view > .vg-box-pane");
      expect(pane.style.transform).toBe("translateX(340px)");
      expect(pane.querySelector("img")).not.toBeNull();
    });

    it("goes on after a flick, though short", () => {
      const { view, finger, title } = open();
      const before = title();
      finger("touchstart", 300, 0);
      finger("touchmove", 280, 10);
      finger("touchmove", 260, 20);
      finger("touchend", 260, 30);
      expect(title()).not.toBe(before);
      expect(view.querySelectorAll(".vg-box-pane, [data-vg-leaving]").length).toBe(0);
    });

    it("goes on past a third of the width, and back the other way", () => {
      const { finger, title } = open();
      const first = title();
      finger("touchstart", 300, 0);
      for (let i = 1; i <= 10; i++) finger("touchmove", 300 - 15 * i, i * 100);
      finger("touchend", 150, 1100);
      const second = title();
      expect(second).not.toBe(first);
      finger("touchstart", 100, 2000);
      for (let i = 1; i <= 10; i++) finger("touchmove", 100 + 15 * i, 2000 + i * 100);
      finger("touchend", 250, 3100);
      expect(title()).toBe(first);
    });

    it("springs back after a short, slow drag", () => {
      const { view, finger, title } = open();
      const before = title();
      finger("touchstart", 300, 0);
      finger("touchmove", 280, 300);
      finger("touchmove", 260, 600);
      finger("touchend", 260, 900);
      expect(title()).toBe(before);
      expect(shown(view).style.transform).toBe("");
      expect(view.querySelectorAll(".vg-box-pane").length).toBe(0);
    });

    it("doesn't swipe while zoomed in: the finger pans", () => {
      const { view, finger, title } = open();
      const before = title();
      key(view, "+");
      expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
      finger("touchstart", 300, 0);
      expect(finger("touchmove", 100, 50).defaultPrevented).toBe(false);
      finger("touchend", 100, 60);
      expect(title()).toBe(before);
      expect(view.querySelectorAll(".vg-box-pane").length).toBe(0);
    });

    it("hands over to the pinch when a second finger lands", () => {
      const { view, finger } = open();
      finger("touchstart", 300, 0);
      finger("touchmove", 240, 50);
      const e = new Event("touchstart", { bubbles: true, cancelable: true });
      Object.defineProperty(e, "touches", {
        value: [
          { clientX: 240, clientY: 200, target: view },
          { clientX: 100, clientY: 300, target: view },
        ],
      });
      view.dispatchEvent(e);
      expect(shown(view).style.transform).toBe("");
      expect(view.querySelectorAll(".vg-box-pane").length).toBe(0);
    });

    it("rubber-bands at an end with wrap off, and doesn't move on", () => {
      document.body.innerHTML = golden("visualci").replace(
        '<section class="vg" data-vg ',
        '<section class="vg" data-vg data-vg-wrap="off" ',
      );
      hydrate(q(".vg"));
      click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
      const view = q(".vg-box-view");
      Object.defineProperty(view, "clientWidth", { configurable: true, value: 400 });
      const before = q(".vg-box-title").textContent;
      const finger = (type: string, x: number, at: number) => {
        const e = new Event(type, { bubbles: true, cancelable: true });
        const t = { clientX: x, clientY: 200, target: view };
        Object.defineProperty(e, "touches", { value: type === "touchend" ? [] : [t] });
        Object.defineProperty(e, "changedTouches", { value: [t] });
        Object.defineProperty(e, "timeStamp", { value: at });
        view.dispatchEvent(e);
      };
      // Back from the first screen: nothing there.
      finger("touchstart", 100, 0);
      finger("touchmove", 300, 100);
      const moved = Number(/translateX\((-?[\d.]+)px\)/.exec(shown(view).style.transform)![1]);
      expect(moved).toBeGreaterThan(0);
      expect(moved).toBeLessThan(100);
      finger("touchend", 300, 110);
      expect(q(".vg-box-title").textContent).toBe(before);
      expect(shown(view).style.transform).toBe("");
    });

    it("pulls down to close", () => {
      const { finger } = open();
      finger("touchstart", 200, 0, 100);
      finger("touchmove", 205, 100, 200);
      finger("touchmove", 205, 200, 300);
      finger("touchend", 205, 300, 300);
      expect(q<HTMLDialogElement>("dialog.vg-box").open).toBe(false);
    });
  });

  it("stops at the ends with wrap off (data-vg-wrap=off), disabling the button that can't move", () => {
    page("text");
    expect(q("[data-vg]").getAttribute("data-vg-wrap")).toBe("off");
    const cards = qa(".vg-panel:not([hidden]) .vg-card a");
    expect(cards.length).toBe(2);
    click(cards[0]);
    const [prev, next] = qa(".vg-box [data-vg-step]") as HTMLButtonElement[];
    expect([prev.disabled, next.disabled]).toEqual([true, false]);
    const first = q(".vg-box-title").textContent;
    key(q(".vg-box-view"), "ArrowLeft");
    expect(q(".vg-box-title").textContent).toBe(first);
    click(next);
    const last = q(".vg-box-title").textContent;
    expect(last).not.toBe(first);
    expect([prev.disabled, next.disabled]).toEqual([false, true]);
    key(q(".vg-box-view"), "ArrowRight");
    expect(q(".vg-box-title").textContent).toBe(last);
    click(prev);
    expect(q(".vg-box-title").textContent).toBe(first);
  });
});
