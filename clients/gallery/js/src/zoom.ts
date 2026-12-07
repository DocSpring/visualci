/** Zoom in the full-size view: ctrl- or cmd-wheel and a trackpad's pinch, a double-click, two fingers on a touch
 * screen, and the + - and 0 keys. No buttons. The image grows in the layout (a pinch shows a transform only while the
 * fingers are down), so the view's own scrolling pans it, a finger's included; a mouse drags it. A new screen starts
 * unzoomed. */

export interface Zoom {
  /** Back to 1, mid-gesture included (another screen, or the view closing). */
  reset(): void;
  zoomed(): boolean;
  /** The + - and 0 keys; true when the key was zoom's. */
  key(e: KeyboardEvent): boolean;
  /** The arrow keys pan a zoomed image; true when the key was one of them. */
  pan(e: KeyboardEvent): boolean;
  detach(): void;
}

/** Zoom for the full-size view; with `zoomable` false, only the keys pan (nothing zooms). */
export function attachZoom(view: HTMLElement, zoomable: boolean): Zoom {
  const MAX_ZOOM = 8;
  /** The least zoom: where the whole image fits the view. A full-page capture opens filling the view's width and
   * scrolls, so it can zoom out below 1 until it fits whole; a shot that already fits stops at 1. */
  let minZoom = 1;
  const clampZoom = (n: number) => Math.min(Math.max(n, minZoom), MAX_ZOOM);
  /** At 1: the zoom at which the whole image fits inside the view's padding. */
  function fitFloor(img: HTMLImageElement): number {
    const r = img.getBoundingClientRect();
    if (!r.width || !r.height) return 1;
    const cs = getComputedStyle(view);
    const w = view.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    const h = view.clientHeight - parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom);
    return w > 0 && h > 0 ? Math.min(1, w / r.width, h / r.height) : 1;
  }
  let scale = 1;
  let baseWidth = 0;
  function zoomTo(next: number, x?: number, y?: number, glide = false) {
    const img = view.querySelector<HTMLImageElement>("img");
    if (!zoomable || !img) return;
    if (scale === 1) minZoom = fitFloor(img);
    const to = clampZoom(next);
    if (to === scale) return;
    const box = view.getBoundingClientRect();
    const before = img.getBoundingClientRect();
    // The image point under the pointer (or the view's middle) stays where it is.
    const sx = box.left + (x ?? box.width / 2);
    const sy = box.top + (y ?? box.height / 2);
    if (scale === 1) startZoom(before.width || Number(img.getAttribute("width")) || 0);
    const ratio = to / scale;
    scale = to;
    if (scale === 1) {
      resetZoom();
    } else {
      view.setAttribute("data-vg-zoomed", "");
      img.style.width = `${Math.round(baseWidth * scale)}px`;
      placeImage(img, sx - (sx - before.left) * ratio, sy - (sy - before.top) * ratio);
    }
    if (glide) settle(img, before);
  }
  /** Scrolls the view so the image's top-left is at (left, top) on screen, as far as the view can scroll. */
  function placeImage(img: HTMLImageElement, left: number, top: number) {
    const now = img.getBoundingClientRect();
    view.scrollLeft += now.left - left;
    view.scrollTop += now.top - top;
  }
  /** Leaving 1: the image's width then, and the view's height held where it is, so the box neither grows nor moves
   * while the image zooms and scrolls inside it (a view sized by its image would grow with a wider zoomed one). */
  function startZoom(width: number) {
    baseWidth = width;
    const height = view.getBoundingClientRect().height;
    if (height) view.style.height = `${height}px`;
  }
  /** Back at 1: the view sizes as it did. */
  function endZoom() {
    view.removeAttribute("data-vg-zoomed");
    view.style.removeProperty("height");
  }
  function resetZoom() {
    endPinch(false);
    scale = 1;
    endZoom();
    view.querySelector<HTMLImageElement>("img")?.style.removeProperty("width");
  }
  /** Zooms to `next` about a point on screen. */
  const zoomAt = (next: number, clientX: number, clientY: number, glide = false) => {
    const rect = view.getBoundingClientRect();
    zoomTo(next, clientX - rect.left, clientY - rect.top, glide);
  };
  const onWheel = (e: WheelEvent) => {
    // A plain wheel scrolls; with ctrl (a trackpad's pinch sends that) or cmd it zooms.
    if (!(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    // A mouse's notch (about 100) zooms by a quarter; a pinch sends many small steps. Lines and pages count as 20 px.
    const dy = e.deltaMode === 0 ? e.deltaY : e.deltaY * 20;
    zoomAt(scale * Math.exp(-Math.max(-50, Math.min(50, dy)) * 0.005), e.clientX, e.clientY);
  };
  const onDouble = (e: MouseEvent) => {
    if (!(e.target as Element).closest?.("img")) return;
    zoomAt(scale !== 1 ? 1 : 2, e.clientX, e.clientY);
  };

  // Two fingers: touch events, not pointer events. The view lets the browser pan (touch-action: pan-x pan-y), and a
  // browser that decides two moving fingers are a pan cancels their pointers mid-pinch; touch events keep coming, and
  // cancelling their moves keeps the pan from starting. While the fingers are down the image only moves by a
  // transform, one frame at a time, scaled from where the gesture started (so in and out are the same motion); its
  // width and the view's scroll change once, when a finger lifts.
  interface Pinch {
    img: HTMLImageElement;
    distance: number;
    /** The zoom when the fingers came down. */
    scale: number;
    /** The image's untransformed top-left on screen at the start, and the view's scroll then. */
    left: number;
    top: number;
    scrollLeft: number;
    scrollTop: number;
    /** The image point under the fingers' midpoint at the start, in its own pixels. */
    px: number;
    py: number;
    /** The latest midpoint and distance, and the zoom the transform shows. */
    mx: number;
    my: number;
    d: number;
    shown: number;
    frame: number;
  }
  let pinch: Pinch | null = null;
  // The fingers anywhere in the view, on the image or the space around it: targetTouches would count only those that
  // came down on the same element, so one finger on the image and one beside it wouldn't pinch.
  const inView = (e: TouchEvent) =>
    Array.prototype.filter.call(e.touches, (t: Touch) => view.contains(t.target as Node)) as Touch[];
  const touchPair = (e: TouchEvent) => {
    const t = inView(e);
    return t.length === 2 ? [t[0], t[1]] : null;
  };
  function startPinch(a: Touch, b: Touch) {
    const img = view.querySelector<HTMLImageElement>("img");
    if (!img) return;
    if (scale === 1) {
      minZoom = fitFloor(img);
      startZoom(img.getBoundingClientRect().width || Number(img.getAttribute("width")) || 0);
    }
    const rect = img.getBoundingClientRect();
    const mx = (a.clientX + b.clientX) / 2;
    const my = (a.clientY + b.clientY) / 2;
    const d = Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
    pinch = {
      img,
      distance: d,
      scale,
      left: rect.left,
      top: rect.top,
      scrollLeft: view.scrollLeft,
      scrollTop: view.scrollTop,
      px: mx - rect.left,
      py: my - rect.top,
      mx,
      my,
      d,
      shown: scale,
      frame: 0,
    };
    img.style.transformOrigin = "0 0";
    img.style.willChange = "transform";
  }
  /** Where the image's untransformed top-left is now: the browser may still have scrolled the view. */
  const pinchOrigin = (p: Pinch) => [p.left - (view.scrollLeft - p.scrollLeft), p.top - (view.scrollTop - p.scrollTop)];
  function drawPinch(p: Pinch) {
    p.frame = 0;
    p.shown = p.distance > 0 ? clampZoom((p.scale * p.d) / p.distance) : p.scale;
    const k = p.shown / p.scale;
    const [left, top] = pinchOrigin(p);
    // The image point that was under the fingers stays under their midpoint, wherever it moves.
    const tx = p.mx - left - p.px * k;
    const ty = p.my - top - p.py * k;
    p.img.style.transform = `translate(${tx}px, ${ty}px) scale(${k})`;
  }
  /** Ends a pinch; with `commit`, the zoom it shows becomes the layout's, the image staying where it is on screen. */
  function endPinch(commit: boolean) {
    const p = pinch;
    if (!p) return;
    pinch = null;
    if (p.frame) cancelAnimationFrame(p.frame);
    // The last move may still be waiting for its frame.
    if (commit) drawPinch(p);
    const shownAt = p.img.getBoundingClientRect();
    p.img.style.removeProperty("transform");
    p.img.style.removeProperty("transform-origin");
    p.img.style.removeProperty("will-change");
    if (!commit || !p.img.isConnected) return;
    // A pinch that ends a hair from 1 lands on it.
    scale = Math.abs(p.shown - 1) < 0.03 ? 1 : p.shown;
    if (scale === 1) {
      endZoom();
      p.img.style.removeProperty("width");
    } else {
      view.setAttribute("data-vg-zoomed", "");
      p.img.style.width = `${Math.round(baseWidth * scale)}px`;
    }
    placeImage(p.img, shownAt.left, shownAt.top);
    settle(p.img, shownAt);
  }
  /** Where the layout can't put the image where the pinch showed it (back to fitting the view, or centred while
   * it's smaller than the view), it glides there from where it was rather than jumping; with reduced motion, it
   * jumps. */
  function settle(img: HTMLImageElement, from: DOMRect) {
    const to = img.getBoundingClientRect();
    if (!to.width || (Math.abs(to.left - from.left) < 1 && Math.abs(to.top - from.top) < 1)) return;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches || typeof img.animate !== "function") return;
    const k = from.width / to.width;
    img.animate(
      [
        {
          transformOrigin: "0 0",
          transform: `translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${k})`,
        },
        { transformOrigin: "0 0", transform: "none" },
      ],
      { duration: 180, easing: "ease-out" },
    );
  }
  // A double tap zooms to 2.5 about the tapped point, or back to fitting the view, gliding there. Taps are counted by
  // hand: a browser's dblclick doesn't come reliably from a finger. A tap is one finger down and up again quickly with
  // little movement; a second within 300 ms of the first lifting and 30 px of it, with no pinch between, is a double
  // tap. The first tap does what it always did, with no wait; the second's touchend is cancelled, so the browser
  // neither clicks nor zooms the page (touch-action already rules out its double-tap zoom).
  const TAP_ZOOM = 2.5;
  let press: { x: number; y: number; at: number; moved: boolean } | null = null;
  let lastTap: { x: number; y: number; at: number } | null = null;
  const onTouchStart = (e: TouchEvent) => {
    const fingers = inView(e);
    press =
      fingers.length === 1 && e.touches.length === 1
        ? { x: fingers[0].clientX, y: fingers[0].clientY, at: e.timeStamp, moved: false }
        : null;
    if (fingers.length > 1) lastTap = null;
    const pair = touchPair(e);
    if (!pair) return;
    // The browser neither pans nor zooms the page with these two fingers.
    if (e.cancelable) e.preventDefault();
    endPinch(true);
    startPinch(pair[0], pair[1]);
  };
  const onTouchMove = (e: TouchEvent) => {
    const t = inView(e)[0];
    if (press && t && Math.hypot(t.clientX - press.x, t.clientY - press.y) > 10) press.moved = true;
    const pair = touchPair(e);
    if (!pinch || !pair) return;
    if (e.cancelable) e.preventDefault();
    const [a, b] = pair;
    pinch.mx = (a.clientX + b.clientX) / 2;
    pinch.my = (a.clientY + b.clientY) / 2;
    pinch.d = Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
    const p = pinch;
    if (!p.frame) p.frame = requestAnimationFrame(() => drawPinch(p));
  };
  const onTouchEnd = (e: TouchEvent) => {
    if (pinch && inView(e).length < 2) endPinch(true);
    const tap = press && !press.moved && e.touches.length === 0 && e.timeStamp - press.at < 300 ? press : null;
    press = null;
    if (!tap) {
      if (e.touches.length === 0) lastTap = null;
      return;
    }
    const prev = lastTap;
    if (prev && tap.at - prev.at < 300 && Math.hypot(tap.x - prev.x, tap.y - prev.y) < 30) {
      lastTap = null;
      if (e.cancelable) e.preventDefault();
      zoomAt(scale !== 1 ? 1 : TAP_ZOOM, tap.x, tap.y, true);
    } else {
      lastTap = { x: tap.x, y: tap.y, at: e.timeStamp };
    }
  };

  // A mouse (or pen) drags a zoomed image; a finger pans it through the view's own scrolling.
  let drag: { id: number; x: number; y: number; left: number; top: number } | null = null;
  const onDown = (e: PointerEvent) => {
    if (e.pointerType === "touch" || scale <= 1 || e.button !== 0 || drag) return;
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, left: view.scrollLeft, top: view.scrollTop };
    e.preventDefault();
  };
  const onMove = (e: PointerEvent) => {
    if (!drag || e.pointerId !== drag.id) return;
    view.scrollLeft = drag.left - (e.clientX - drag.x);
    view.scrollTop = drag.top - (e.clientY - drag.y);
  };
  const onUp = (e: PointerEvent) => {
    if (drag && e.pointerId === drag.id) drag = null;
  };
  /** Zoomed in, the arrow keys pan the image (0 or - goes back to stepping through the screens). */
  function panKey(e: KeyboardEvent): boolean {
    if (e.ctrlKey || e.metaKey || e.altKey) return false;
    const by = Math.round(Math.max(view.clientWidth, view.clientHeight) * 0.1) || 40;
    const move: Record<string, [number, number]> = {
      ArrowLeft: [-by, 0],
      ArrowRight: [by, 0],
      ArrowUp: [0, -by],
      ArrowDown: [0, by],
    };
    const m = move[e.key];
    if (!m) return false;
    view.scrollLeft += m[0];
    view.scrollTop += m[1];
    return true;
  }
  function zoomKey(e: KeyboardEvent): boolean {
    if (!zoomable || e.ctrlKey || e.metaKey || e.altKey) return false;
    if (e.key === "+" || e.key === "=") zoomTo(scale * 1.25);
    else if (e.key === "-" || e.key === "_") zoomTo(scale / 1.25);
    else if (e.key === "0") zoomTo(1);
    else return false;
    return true;
  }

  const listeners: [string, EventListener, AddEventListenerOptions?][] = zoomable
    ? [
        ["wheel", onWheel as EventListener, { passive: false }],
        ["dblclick", onDouble as EventListener],
        ["pointerdown", onDown as EventListener],
        ["pointermove", onMove as EventListener],
        ["pointerup", onUp as EventListener],
        ["pointercancel", onUp as EventListener],
        ["touchstart", onTouchStart as EventListener, { passive: false }],
        ["touchmove", onTouchMove as EventListener, { passive: false }],
        ["touchend", onTouchEnd as EventListener],
        ["touchcancel", onTouchEnd as EventListener],
      ]
    : [];
  for (const [type, fn, opts] of listeners) view.addEventListener(type, fn, opts);
  return {
    reset() {
      resetZoom();
      drag = null;
    },
    zoomed: () => scale > 1,
    key: zoomKey,
    pan: panKey,
    detach() {
      for (const [type, fn] of listeners) view.removeEventListener(type, fn);
    },
  };
}
