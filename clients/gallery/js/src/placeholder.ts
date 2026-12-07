/**
 * What a card or the full-size view shows until its image loads: the image's average colour, and over it a blur of
 * the image drawn from its ThumbHash (https://evanw.github.io/thumbhash/). Both go on the image element's own
 * background through the CSSOM: a strict style-src allows that (it forbids style attributes, not element.style), and
 * gradients are no URL, so img-src needn't allow data: either. Being the image's own background, the placeholder
 * shows and hides with it (themes, tabs, the view's steps) and goes when it loads.
 *
 * The decoder follows Evan Wallace's reference thumbHashToRGBA (MIT, https://github.com/evanw/thumbhash), sampling
 * at any point of the image rather than filling a 32 px grid: a dozen soft gradients need a dozen samples.
 */

/** The image's colour (r, g, b from 0 to 255, alpha from 0 to 1) at a point, `u` across and `v` down, each 0 to 1. */
export type Sampler = (u: number, v: number) => [number, number, number, number];

/** A sampler for a base64 ThumbHash, or null when it doesn't decode to one. */
export function thumbhashSampler(base64: string): Sampler | null {
  let hash: number[];
  try {
    const raw = atob(base64);
    hash = [];
    for (let i = 0; i < raw.length; i++) hash.push(raw.charCodeAt(i));
  } catch {
    return null;
  }
  if (hash.length < 5) return null;
  const header24 = hash[0] | (hash[1] << 8) | (hash[2] << 16);
  const header16 = hash[3] | (hash[4] << 8);
  const lDc = (header24 & 63) / 63;
  const pDc = ((header24 >> 6) & 63) / 31.5 - 1;
  const qDc = ((header24 >> 12) & 63) / 31.5 - 1;
  const lScale = ((header24 >> 18) & 31) / 31;
  const hasAlpha = header24 >> 23 !== 0;
  const pScale = ((header16 >> 3) & 63) / 63;
  const qScale = ((header16 >> 9) & 63) / 63;
  const isLandscape = header16 >> 15 !== 0;
  const lx = Math.max(3, isLandscape ? (hasAlpha ? 5 : 7) : header16 & 7);
  const ly = Math.max(3, isLandscape ? header16 & 7 : hasAlpha ? 5 : 7);
  if (hasAlpha && hash.length < 6) return null;
  const aDc = hasAlpha ? (hash[5] & 15) / 15 : 1;
  const aScale = (hash[5] >> 4) / 15;

  // The varying factors, saturation boosted by 1.25 to make up for the quantization (as the reference does).
  const acStart = hasAlpha ? 6 : 5;
  let acIndex = 0;
  let short = false;
  const channel = (nx: number, ny: number, scale: number): number[] => {
    const ac: number[] = [];
    for (let cy = 0; cy < ny; cy++)
      for (let cx = cy ? 0 : 1; cx * ny < nx * (ny - cy); cx++) {
        const byte = hash[acStart + (acIndex >> 1)];
        if (byte === undefined) short = true;
        ac.push(((((byte ?? 0) >> ((acIndex++ & 1) << 2)) & 15) / 7.5 - 1) * scale);
      }
    return ac;
  };
  const lAc = channel(lx, ly, lScale);
  const pAc = channel(3, 3, pScale * 1.25);
  const qAc = channel(3, 3, qScale * 1.25);
  const aAc = hasAlpha ? channel(5, 5, aScale) : [];
  if (short) return null;

  const nx = Math.max(lx, hasAlpha ? 5 : 3);
  const ny = Math.max(ly, hasAlpha ? 5 : 3);
  return (u, v) => {
    const fx: number[] = [];
    const fy: number[] = [];
    for (let cx = 0; cx < nx; cx++) fx.push(Math.cos(Math.PI * u * cx));
    for (let cy = 0; cy < ny; cy++) fy.push(Math.cos(Math.PI * v * cy));
    let l = lDc;
    let p = pDc;
    let q = qDc;
    let a = aDc;
    for (let cy = 0, j = 0; cy < ly; cy++)
      for (let cx = cy ? 0 : 1, fy2 = fy[cy] * 2; cx * ly < lx * (ly - cy); cx++, j++) l += lAc[j] * fx[cx] * fy2;
    for (let cy = 0, j = 0; cy < 3; cy++)
      for (let cx = cy ? 0 : 1, fy2 = fy[cy] * 2; cx < 3 - cy; cx++, j++) {
        const f = fx[cx] * fy2;
        p += pAc[j] * f;
        q += qAc[j] * f;
      }
    if (hasAlpha)
      for (let cy = 0, j = 0; cy < 5; cy++)
        for (let cx = cy ? 0 : 1, fy2 = fy[cy] * 2; cx < 5 - cy; cx++, j++) a += aAc[j] * fx[cx] * fy2;
    const b = l - (2 / 3) * p;
    const r = (3 * l - b + q) / 2;
    const g = r - q;
    const byte = (x: number) => Math.round(Math.max(0, 255 * Math.min(1, x)));
    return [byte(r), byte(g), byte(b), Math.max(0, Math.min(1, a))];
  };
}

const num = (x: number) => String(Math.round(x * 10) / 10);

/**
 * The blur as CSS background layers: a soft ellipse of the image's colour at the centre of each cell of a small grid,
 * each fading out by its neighbours' centres, so every centre shows its own colour and the colours blend between.
 * `imageRatio` is the image's width over its height. `boxRatio`, when given, is the box's: the image covers it from
 * its top-left corner (a card), so only that part is drawn; null draws the whole image (the full-size view).
 */
export function blurLayers(sample: Sampler, imageRatio: number, boxRatio: number | null): string {
  const box = boxRatio ?? imageRatio;
  let uMax = 1;
  let vMax = 1;
  if (boxRatio !== null) {
    if (imageRatio < boxRatio) vMax = imageRatio / boxRatio;
    else uMax = boxRatio / imageRatio;
  }
  const cols = box >= 1 ? 4 : 3;
  const rows = Math.max(2, Math.min(7, Math.round(cols / box)));
  const layers: string[] = [];
  for (let j = 0; j < rows; j++)
    for (let i = 0; i < cols; i++) {
      const x = (i + 0.5) / cols;
      const y = (j + 0.5) / rows;
      const c = sample(x * uMax, y * vMax);
      const rgb = `${c[0]},${c[1]},${c[2]}`;
      layers.push(
        `radial-gradient(${num(100 / cols)}% ${num(100 / rows)}% at ${num(x * 100)}% ${num(y * 100)}%,` +
          `rgba(${rgb},${num(c[3])}),rgba(${rgb},0))`,
      );
    }
  return layers.join(",");
}

/** A CSS aspect-ratio's value as a number (`16 / 10`, `1.6`), or null for `auto` or anything else. */
export function ratioOf(css: string): number | null {
  const m = /^\s*([\d.]+)\s*(?:\/\s*([\d.]+))?\s*$/.exec(css.replace(/^auto\s+/, ""));
  if (!m) return null;
  const r = Number(m[1]) / (m[2] === undefined ? 1 : Number(m[2]));
  return r > 0 && isFinite(r) ? r : null;
}

/** Clears a placeholder once its image has loaded (or failed): a transparent image doesn't keep it behind. */
function clearOnLoad(img: HTMLImageElement) {
  const clear = () => {
    img.removeEventListener("load", clear);
    img.removeEventListener("error", clear);
    img.style.removeProperty("background-color");
    img.style.removeProperty("background-image");
    img.style.removeProperty("background-size");
    // The size a whole picture had while it loaded (fitWhileLoading); a zoom's width stays.
    img.style.removeProperty("height");
    if (!img.closest("[data-vg-zoomed]")) img.style.removeProperty("width");
  };
  img.addEventListener("load", clear);
  img.addEventListener("error", clear);
}

const loaded = (img: HTMLImageElement) => img.complete && img.naturalWidth > 0;

/**
 * Paints a card image's placeholder unless it has loaded. A card shown whole (fit contain) keeps the card's own
 * background: its picture doesn't fill the box, so a box of colour would be the wrong shape. `boxRatio` is the card's.
 */
export function paintCard(img: HTMLImageElement, boxRatio: number | null) {
  if (loaded(img)) return;
  const color = img.getAttribute("data-vg-color");
  const hash = img.getAttribute("data-vg-thumbhash");
  if (!color && !hash) return;
  if (color) img.style.backgroundColor = color;
  const sample = hash ? thumbhashSampler(hash) : null;
  const ratio = Number(img.getAttribute("width")) / Number(img.getAttribute("height"));
  if (sample && ratio > 0 && isFinite(ratio)) img.style.backgroundImage = blurLayers(sample, ratio, boxRatio);
  clearOnLoad(img);
}

/** Paints every card image's placeholder in a gallery. The cards of a panel share a shape, so its ratio is read once. */
export function paintCards(root: Element) {
  const ratios: Record<string, number | null> = {};
  const imgs = root.querySelectorAll<HTMLImageElement>("img.vg-img[data-vg-color], img.vg-img[data-vg-thumbhash]");
  for (let i = 0; i < imgs.length; i++) {
    const img = imgs[i];
    const thumb = img.closest(".vg-thumb");
    if (!thumb || img.closest(".vg-card")?.getAttribute("data-vg-fit") === "contain") continue;
    const shape = img.closest("[data-vg-shape]")?.getAttribute("data-vg-shape") ?? "";
    if (!(shape in ratios)) ratios[shape] = ratioOf(getComputedStyle(thumb).aspectRatio || "");
    paintCard(img, ratios[shape]);
  }
}

/**
 * Paints the full-size view's picture's placeholder while it loads: the card's thumbnail stretched over it when that
 * has loaded (the same picture, sharper than any blur), else the blur; the colour under either.
 */
export function paintFull(big: HTMLImageElement, card: HTMLImageElement) {
  if (loaded(big)) return;
  const color = card.getAttribute("data-vg-color");
  const hash = card.getAttribute("data-vg-thumbhash");
  const thumb = loaded(card) ? card.currentSrc || card.src : "";
  if (color) big.style.backgroundColor = color;
  if (thumb) {
    // JSON's string escapes (\" and \\) are CSS's too, and a manifest's URLs have no line breaks.
    big.style.backgroundImage = `url(${JSON.stringify(thumb)})`;
    big.style.backgroundSize = "100% 100%";
  } else {
    const sample = hash ? thumbhashSampler(hash) : null;
    const ratio = Number(card.getAttribute("width")) / Number(card.getAttribute("height"));
    if (sample && ratio > 0 && isFinite(ratio)) big.style.backgroundImage = blurLayers(sample, ratio, null);
  }
  if (!color && !big.style.backgroundImage) return;
  clearOnLoad(big);
  // Measured once the view is laid out: show() runs before the dialog opens.
  if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => fitWhileLoading(big));
}

const px = (v: string) => parseFloat(v) || 0;

/**
 * A picture shown whole (the view's data-vg-fit) is sized by its own pixels (width: auto), which it hasn't got while
 * it loads, so it would collapse to nothing, placeholder and all. Until it loads it gets the size it will have: its
 * own, scaled down to fit its parent (the view, or a swipe's pane) as the CSS will fit it.
 */
function fitWhileLoading(big: HTMLImageElement) {
  const host = big.parentElement;
  const view = big.closest(".vg-box-view");
  if (loaded(big) || !big.style.backgroundColor || !host || !view?.hasAttribute("data-vg-fit")) return;
  if (view.hasAttribute("data-vg-zoomed")) return;
  const hs = getComputedStyle(host);
  const bs = getComputedStyle(big);
  const w = Number(big.getAttribute("width"));
  const h = Number(big.getAttribute("height"));
  // As the CSS fits it: its content box (the border sits outside) within the parent's.
  const roomW = host.clientWidth - px(hs.paddingLeft) - px(hs.paddingRight);
  const roomH = host.clientHeight - px(hs.paddingTop) - px(hs.paddingBottom);
  const max = widthCap(bs.maxWidth, roomW);
  const scale = Math.min(1, Math.min(roomW, max) / w, roomH / h);
  if (!(scale > 0) || !isFinite(scale)) return;
  big.style.width = `${w * scale}px`;
  big.style.height = `${h * scale}px`;
}

/** A computed max-width in pixels: `none` is the room; a length, a percentage of the room, or a min() of those (the
 * portrait view's `min(100%, 390px)`) is the smallest of them. */
function widthCap(maxWidth: string, room: number): number {
  let cap = room;
  const re = /([\d.]+)(px|%)/g;
  for (let m = re.exec(maxWidth); m; m = re.exec(maxWidth))
    cap = Math.min(cap, m[2] === "%" ? (room * Number(m[1])) / 100 : Number(m[1]));
  return cap;
}
