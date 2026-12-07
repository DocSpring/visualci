/** How the full-size view goes from one picture to the next, and the swipe that steps on touch screens.
 *
 * The section's data-vg-transition and data-vg-transition-ms are "mobile tablet desktop" lists (render.ts writes them
 * when they aren't the defaults). Every kind swaps only once the next picture has decoded (hydrate.ts), so the empty
 * view never shows; this only animates the swap. A swipe moves the picture with the finger, its neighbour coming in
 * beside it, and on release either goes on to the neighbour or springs back. */
import { DEVICES, TRANSITION_DEFAULTS, TRANSITION_MS } from "./model.js";
import type { Device, TransitionKind } from "./model.js";

export interface Transition {
  kind: TransitionKind;
  ms: number;
}
export type Transitions = Record<Device, Transition>;

const KINDS: readonly string[] = ["none", "slide", "crossfade"];

export function transitionsOf(root: HTMLElement): Transitions {
  const kinds = (root.getAttribute("data-vg-transition") ?? "").split(" ");
  const ms = (root.getAttribute("data-vg-transition-ms") ?? "").split(" ").map((x) => (x === "" ? NaN : Number(x)));
  const out = {} as Transitions;
  DEVICES.forEach((d, i) => {
    const kind = KINDS.includes(kinds[i]) ? (kinds[i] as TransitionKind) : TRANSITION_DEFAULTS[d];
    out[d] = { kind, ms: Number.isFinite(ms[i]) && ms[i] >= 0 ? ms[i] : TRANSITION_MS[kind] };
  });
  return out;
}

const query = (q: string) => typeof matchMedia === "function" && matchMedia(q).matches;
const reducedMotion = () => query("(prefers-reduced-motion: reduce)");

/** The reader's device: a touch screen (coarse pointer, no hover) under 768 px wide is mobile, a wider one tablet;
 * anything with a fine pointer or hover is desktop. */
export function device(): Device {
  if (!query("(pointer: coarse) and (hover: none)")) return "desktop";
  return window.innerWidth < 768 ? "mobile" : "tablet";
}

/** The transition for this device now: none when the reader prefers reduced motion. */
export function currentTransition(all: Transitions): Transition {
  return reducedMotion() ? { kind: "none", ms: 0 } : all[device()];
}

const canAnimate = (el: Element) => typeof (el as HTMLElement).animate === "function";

/** Removes what a running transition or swipe left in the view: leaving pictures, neighbour panes, transforms. */
function settle(view: HTMLElement) {
  for (const el of Array.from(view.children) as HTMLElement[]) {
    if (el.hasAttribute("data-vg-leaving") || el.classList.contains("vg-box-pane")) el.remove();
    else {
      for (const a of el.getAnimations?.() ?? []) a.cancel();
      el.style.transform = "";
      el.style.opacity = "";
    }
  }
  view.removeAttribute("data-vg-moving");
}

/** Puts `next` in the view in place of what it shows. `dir` is the step: 1 forward (the old picture leaves to the
 * left, the new comes in from the right), -1 back (mirrored), 0 not a step (no animation: opening, a switch). */
export function swapIn(view: HTMLElement, next: Node | null, how: Transition, dir: number): void {
  settle(view);
  const prior = view.querySelector("img");
  const animate =
    prior !== null &&
    next instanceof HTMLImageElement &&
    how.kind !== "none" &&
    how.ms > 0 &&
    dir !== 0 &&
    canAnimate(next);
  const was = animate ? prior.getBoundingClientRect() : null;
  if (next) view.replaceChildren(next);
  else view.replaceChildren();
  view.scrollTop = 0;
  view.scrollLeft = 0;
  if (!animate || !was) return;
  // The old picture stays where it was, over the new, for as long as it takes to leave.
  const at = view.getBoundingClientRect();
  prior.setAttribute("data-vg-leaving", "");
  prior.style.cssText =
    `left:${was.left - at.left - view.clientLeft}px;top:${was.top - at.top - view.clientTop}px;` +
    `width:${was.width}px;height:${was.height}px`;
  view.append(prior);
  view.setAttribute("data-vg-moving", "");
  const timing: KeyframeAnimationOptions = { duration: how.ms, easing: how.kind === "slide" ? "ease-out" : "linear" };
  const width = view.clientWidth;
  const out =
    how.kind === "slide"
      ? prior.animate([{ transform: "none" }, { transform: `translateX(${-dir * width}px)` }], timing)
      : prior.animate([{ opacity: 1 }, { opacity: 0 }], timing);
  if (how.kind === "slide")
    next.animate([{ transform: `translateX(${dir * width}px)` }, { transform: "none" }], timing);
  else next.animate([{ opacity: 0 }, { opacity: 1 }], timing);
  out.addEventListener("finish", () => {
    prior.remove();
    if (!view.querySelector("[data-vg-leaving]")) view.removeAttribute("data-vg-moving");
  });
}

export interface SwipeHost {
  zoomed(): boolean;
  /** The picture `by` steps away, to show beside the current one while a finger drags; null at an end (wrap off, or
   * one screen). */
  neighbour(by: number): HTMLElement | null;
  /** Steps `by` to the neighbour, which is already in place: no transition. */
  go(by: number): void;
  close(): void;
  transition(): Transition;
}

/** Past this share of the view's width, or faster than FLICK px/ms, a released swipe goes on. */
const GO_SHARE = 1 / 3;
const FLICK = 0.4;
/** How far a finger moves before the gesture is a swipe (sideways) or a pull (down). */
const SLOP = 8;

/** The swipe: one finger, while the picture isn't zoomed in (a finger pans it then). Sideways steps; down far enough
 * closes. A second finger hands over to the pinch. Returns the detach. */
export function attachSwipe(view: HTMLElement, host: SwipeHost): () => void {
  type Drag = {
    x: number;
    y: number;
    axis: "x" | "y" | null;
    pic: HTMLElement | null;
    /** The neighbours fetched so far, by step (-1, 1): null where there is none. Not a Map: the ES5 build. */
    panes: Record<string, HTMLElement | null | undefined>;
    moves: { x: number; y: number; at: number }[];
    dx: number;
    dy: number;
  };
  let drag: Drag | null = null;

  const width = () => view.clientWidth || 1;
  /** Past an end the picture moves less and less: it rubber-bands. */
  const band = (d: number) => {
    const w = width();
    return (Math.sign(d) * w * (1 - 1 / ((Math.abs(d) * 0.55) / w + 1))) / 2;
  };
  const pane = (g: Drag, by: number) => {
    if (g.panes[by] === undefined) {
      const shown = host.neighbour(by);
      let p: HTMLElement | null = null;
      if (shown) {
        p = document.createElement("div");
        p.className = "vg-box-pane";
        p.setAttribute("aria-hidden", "true");
        p.append(shown);
        view.append(p);
      }
      g.panes[by] = p;
    }
    return g.panes[by] ?? null;
  };
  /** Draws the drag `d` px sideways: the picture with the finger, each neighbour a view's width beside it. */
  const place = (g: Drag, d: number) => {
    if (g.pic) g.pic.style.transform = `translateX(${d}px)`;
    for (const by of [-1, 1]) {
      const p = g.panes[by];
      if (p) p.style.transform = `translateX(${d + by * width()}px)`;
    }
  };
  /** Moves each element to its transform, then calls `done`. */
  const glide = (to: [HTMLElement, string][], ms: number, done: () => void) => {
    if (ms <= 0 || !to.length || !to.every(([el]) => canAnimate(el))) {
      done();
      return;
    }
    let left = to.length;
    for (const [el, target] of to) {
      const a = el.animate([{ transform: el.style.transform || "none" }, { transform: target }], {
        duration: ms,
        easing: "cubic-bezier(0.2, 0.7, 0.3, 1)",
        fill: "forwards",
      });
      a.addEventListener("finish", () => --left === 0 && done());
    }
  };
  /** The finger's speed over its last 100 ms, px/ms, along the drag's axis. */
  const speed = (g: Drag) => {
    const last = g.moves[g.moves.length - 1];
    const from = g.moves.find((m) => last.at - m.at <= 100) ?? last;
    const dt = last.at - from.at;
    if (dt <= 0) return 0;
    return (g.axis === "y" ? last.y - from.y : last.x - from.x) / dt;
  };
  const springBack = (g: Drag) => {
    const to: [HTMLElement, string][] = [];
    if (g.pic) to.push([g.pic, "none"]);
    for (const by of [-1, 1]) {
      const p = g.panes[by];
      if (p) to.push([p, `translateX(${by * width()}px)`]);
    }
    if (g.axis === "y" && g.pic) g.pic.style.opacity = "";
    glide(to, reducedMotion() ? 0 : 220, () => settle(view));
  };

  const onStart = (e: TouchEvent) => {
    if (drag) {
      // A second finger: the pinch's. The picture goes back where it was, at once.
      settle(view);
      drag = null;
      return;
    }
    if (e.touches.length !== 1 || host.zoomed() || !view.hasAttribute("data-vg-fit")) return;
    const t = e.touches[0];
    drag = { x: t.clientX, y: t.clientY, axis: null, pic: null, panes: {}, moves: [], dx: 0, dy: 0 };
  };
  const onMove = (e: TouchEvent) => {
    const g = drag;
    if (!g) return;
    if (e.touches.length !== 1 || host.zoomed()) {
      settle(view);
      drag = null;
      return;
    }
    const t = e.touches[0];
    g.dx = t.clientX - g.x;
    g.dy = t.clientY - g.y;
    g.moves.push({ x: t.clientX, y: t.clientY, at: e.timeStamp });
    if (g.moves.length > 20) g.moves.shift();
    if (!g.axis) {
      if (Math.abs(g.dx) > SLOP && Math.abs(g.dx) >= Math.abs(g.dy)) g.axis = "x";
      else if (g.dy > SLOP && g.dy > Math.abs(g.dx)) g.axis = "y";
      else if (Math.abs(g.dy) > SLOP) {
        drag = null;
        return;
      }
      if (!g.axis) return;
      settle(view);
      g.pic = (view.querySelector(":scope > img, :scope > :not(.vg-box-pane)") as HTMLElement | null) ?? null;
      view.setAttribute("data-vg-moving", "");
    }
    if (e.cancelable) e.preventDefault();
    if (g.axis === "y") {
      if (g.pic) {
        g.pic.style.transform = `translateY(${Math.max(0, g.dy)}px)`;
        g.pic.style.opacity = String(1 - Math.min(0.6, Math.max(0, g.dy) / (view.clientHeight || 1)));
      }
      return;
    }
    const by = g.dx < 0 ? 1 : -1;
    place(g, pane(g, by) ? g.dx : band(g.dx));
  };
  const onEnd = (e: TouchEvent) => {
    const g = drag;
    if (!g || e.touches.length > 0) return;
    drag = null;
    if (!g.axis) return;
    const v = speed(g);
    if (g.axis === "y") {
      if (g.dy > 120 || v > FLICK) {
        settle(view);
        host.close();
      } else springBack(g);
      return;
    }
    const by = g.dx < 0 ? 1 : -1;
    const p = g.panes[by] ?? null;
    const flick = Math.abs(v) > FLICK && Math.sign(v) === Math.sign(g.dx);
    if (!p || !(Math.abs(g.dx) > width() * GO_SHARE || flick)) {
      springBack(g);
      return;
    }
    // On to the neighbour, at the finger's speed (never slower than the transition's own pace).
    const rest = width() - Math.abs(g.dx);
    const pace = Math.max(Math.abs(v), width() / Math.max(host.transition().ms, 250));
    const ms = reducedMotion() ? 0 : Math.min(400, Math.max(80, rest / pace));
    // The other side's pane goes now; this one stays until the neighbour itself is swapped in (hydrate.ts), so the
    // view is never empty while it decodes.
    g.panes[-by]?.remove();
    const to: [HTMLElement, string][] = [[p, "translateX(0px)"]];
    if (g.pic) to.push([g.pic, `translateX(${-by * width()}px)`]);
    glide(to, ms, () => {
      g.pic?.setAttribute("data-vg-leaving", "");
      p.setAttribute("data-vg-leaving", "");
      host.go(by);
    });
  };
  const onCancel = () => {
    if (drag?.axis) springBack(drag);
    drag = null;
  };
  view.addEventListener("touchstart", onStart, { passive: true });
  view.addEventListener("touchmove", onMove, { passive: false });
  view.addEventListener("touchend", onEnd);
  view.addEventListener("touchcancel", onCancel);
  return () => {
    view.removeEventListener("touchstart", onStart);
    view.removeEventListener("touchmove", onMove);
    view.removeEventListener("touchend", onEnd);
    view.removeEventListener("touchcancel", onCancel);
  };
}
