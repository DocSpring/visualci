// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { rgbaToThumbHash, thumbHashToRGBA } from "thumbhash";
import { blurLayers, paintCard, paintCards, paintFull, ratioOf, thumbhashSampler } from "../src/placeholder.js";

/** A w×h test picture: colour gradients across and down, and (with alpha) a fade from opaque to clear. */
function picture(w: number, h: number, alpha: boolean): Uint8Array {
  const rgba = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4;
      rgba[i] = Math.round((255 * x) / (w - 1));
      rgba[i + 1] = Math.round((255 * y) / (h - 1));
      rgba[i + 2] = (x * 7 + y * 13) % 256;
      rgba[i + 3] = alpha ? Math.round((255 * (w - 1 - x)) / (w - 1)) : 255;
    }
  return rgba;
}

const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString("base64");

describe("the ThumbHash decoder", () => {
  for (const [w, h, alpha] of [
    [100, 60, false],
    [40, 100, false],
    [100, 100, true],
    [30, 90, true],
  ] as const) {
    it(`matches the reference at every pixel of a ${w}x${h}${alpha ? " transparent" : ""} picture`, () => {
      const hash = rgbaToThumbHash(w, h, picture(w, h, alpha));
      const want = thumbHashToRGBA(hash);
      const sample = thumbhashSampler(base64(hash))!;
      expect(sample).not.toBeNull();
      let worst = 0;
      for (let y = 0; y < want.h; y++)
        for (let x = 0; x < want.w; x++) {
          const got = sample((x + 0.5) / want.w, (y + 0.5) / want.h);
          const i = (y * want.w + x) * 4;
          // The reference truncates into a Uint8Array; this rounds: at most 1 apart.
          for (let c = 0; c < 3; c++) worst = Math.max(worst, Math.abs(got[c] - want.rgba[i + c]));
          worst = Math.max(worst, Math.abs(got[3] * 255 - want.rgba[i + 3]));
        }
      expect(worst).toBeLessThanOrEqual(1);
    });
  }

  it("refuses what isn't a ThumbHash", () => {
    expect(thumbhashSampler("not base64!")).toBeNull();
    expect(thumbhashSampler("AAAA")).toBeNull();
    const hash = rgbaToThumbHash(100, 60, picture(100, 60, false));
    expect(thumbhashSampler(base64(hash.slice(0, 8)))).toBeNull();
  });
});

describe("the blur", () => {
  const seen: Array<[number, number]> = [];
  const flat = (u: number, v: number): [number, number, number, number] => {
    seen.push([u, v]);
    return [10, 20, 30, 1];
  };

  it("draws a landscape box as a 4 by 3 grid of soft ellipses, each centre its own colour", () => {
    seen.length = 0;
    const css = blurLayers(flat, 1.6, 1.6);
    expect(css.split("radial-gradient(").length - 1).toBe(12);
    expect(css).toContain("radial-gradient(25% 33.3% at 12.5% 16.7%,rgba(10,20,30,1),rgba(10,20,30,0))");
  });

  it("draws only the top of a tall picture covering a landscape card, from its top-left corner", () => {
    seen.length = 0;
    blurLayers(flat, 0.4, 1.6);
    expect(Math.max(...seen.map((s) => s[0]))).toBeCloseTo(7 / 8);
    // A quarter of the height shows: 0.4 / 1.6.
    expect(Math.max(...seen.map((s) => s[1]))).toBeCloseTo((5 / 6) * 0.25);
  });

  it("draws only the left of a wide picture covering a phone card", () => {
    seen.length = 0;
    blurLayers(flat, 2, 0.5);
    expect(Math.max(...seen.map((s) => s[0]))).toBeCloseTo((5 / 6) * 0.25);
    expect(Math.max(...seen.map((s) => s[1]))).toBeLessThan(1);
  });

  it("reads CSS aspect ratios", () => {
    expect(ratioOf("16 / 10")).toBe(1.6);
    expect(ratioOf("1.5")).toBe(1.5);
    expect(ratioOf("auto 4 / 2")).toBe(2);
    expect(ratioOf("auto")).toBeNull();
    expect(ratioOf("")).toBeNull();
  });
});

describe("painting", () => {
  const hash = base64(rgbaToThumbHash(100, 60, picture(100, 60, false)));
  const card = (attrs: string) => {
    document.body.innerHTML = `<section data-vg><div class="vg-panel" data-vg-shape="landscape"><ul><li class="vg-card"><a class="vg-thumb"><img class="vg-img" src="https://example.com/a.webp" width="1440" height="900"${attrs}></a></li></ul></div></section>`;
    return document.querySelector<HTMLImageElement>("img")!;
  };

  it("gives a card's image its colour and blur until it loads, then clears both", () => {
    const img = card(` data-vg-color="#1b1d22" data-vg-thumbhash="${hash}"`);
    paintCards(document.body);
    expect(img.style.backgroundColor).toBe("rgb(27, 29, 34)");
    expect(img.style.backgroundImage).toContain("radial-gradient(");
    img.dispatchEvent(new Event("load"));
    expect(img.style.backgroundColor).toBe("");
    expect(img.style.backgroundImage).toBe("");
  });

  it("gives only the colour without a ThumbHash, and nothing without either", () => {
    const img = card(` data-vg-color="#ffffff"`);
    paintCard(img, 1.6);
    expect(img.style.backgroundColor).toBe("rgb(255, 255, 255)");
    expect(img.style.backgroundImage).toBe("");
    const bare = card("");
    paintCards(document.body);
    expect(bare.getAttribute("style")).toBeNull();
  });

  it("leaves a card shown whole alone: its picture doesn't fill the box", () => {
    const img = card(` data-vg-color="#1b1d22"`);
    img.closest(".vg-card")!.setAttribute("data-vg-fit", "contain");
    paintCards(document.body);
    expect(img.getAttribute("style")).toBeNull();
  });

  it("gives the full-size view's picture the blur while the card's thumbnail hasn't loaded, cleared on error too", () => {
    const shown = card(` data-vg-color="#1b1d22" data-vg-thumbhash="${hash}"`);
    const big = document.createElement("img");
    big.src = "https://example.com/a.png";
    paintFull(big, shown);
    expect(big.style.backgroundColor).toBe("rgb(27, 29, 34)");
    expect(big.style.backgroundImage).toContain("radial-gradient(");
    big.dispatchEvent(new Event("error"));
    expect(big.getAttribute("style")).toBe("");
  });

  it("gives a whole picture its fitted size while it loads, once the view is laid out, and takes it away after", () => {
    const shown = card(` data-vg-color="#1b1d22" data-vg-thumbhash="${hash}"`);
    document.body.insertAdjacentHTML("beforeend", '<div class="vg-box-view" data-vg-fit style="padding: 16px"></div>');
    const view = document.querySelector<HTMLElement>(".vg-box-view")!;
    Object.defineProperty(view, "clientWidth", { value: 832 });
    Object.defineProperty(view, "clientHeight", { value: 532 });
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => frames.push(f));
    const big = document.createElement("img");
    big.setAttribute("width", "1440");
    big.setAttribute("height", "900");
    paintFull(big, shown);
    view.appendChild(big);
    expect(big.style.width).toBe("");
    frames.forEach((f) => f(0));
    // 800 x 500 of room: the height decides, 500 / 900.
    expect(big.style.width).toBe("800px");
    expect(big.style.height).toBe("500px");
    big.dispatchEvent(new Event("load"));
    expect(big.style.width).toBe("");
    expect(big.style.height).toBe("");
    vi.unstubAllGlobals();
  });

  it("stretches the card's thumbnail over the full-size picture when it has loaded", () => {
    const shown = card(` data-vg-color="#1b1d22" data-vg-thumbhash="${hash}"`);
    Object.defineProperty(shown, "complete", { value: true });
    Object.defineProperty(shown, "naturalWidth", { value: 640 });
    const big = document.createElement("img");
    paintFull(big, shown);
    expect(big.style.backgroundImage).toBe('url("https://example.com/a.webp")');
    expect(big.style.backgroundSize).toBe("100% 100%");
  });
});
