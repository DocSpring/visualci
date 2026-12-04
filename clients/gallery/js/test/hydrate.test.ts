// @vitest-environment jsdom
// The behaviour on top of the contract's markup: theme and size for the whole gallery, tabs, the full-size view,
// following the page's theme, and mount() rendering into an empty element.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hydrate, load, mount } from "../src/index.js";

const fixtures = join(import.meta.dirname, "../../contract/fixtures");
const golden = (name: string) => readFileSync(join(fixtures, name, "gallery.html"), "utf8");
const manifest = (name: string) => readFileSync(join(fixtures, name, "manifest.json"), "utf8");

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
const pressed = (s: string) => qa(s).filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.textContent);

describe("hydrate", () => {
  it("starts in the reader's theme at desktop size, and marks the buttons", () => {
    media["(prefers-color-scheme: dark)"] = true;
    const g = page("fleetlayer");
    expect(g.root.dataset.vgTheme).toBe("dark");
    expect(g.root.dataset.vgSize).toBe("desktop");
    expect(pressed("#vg-panel-web [data-vg-set-theme]")).toEqual(["Dark"]);
    expect(pressed("#vg-panel-web [data-vg-set-size]")).toEqual(["Desktop"]);
  });

  it("starts at phone size on a narrow screen", () => {
    media["(max-width: 47.99rem)"] = true;
    expect(page("fleetlayer").root.dataset.vgSize).toBe("phone");
  });

  it("switches theme and size for every card, and each card links to the image it shows", () => {
    const g = page("fleetlayer");
    click(q('#vg-panel-web [data-vg-set-theme="dark"]'));
    expect(g.root.dataset.vgTheme).toBe("dark");
    expect(q('[data-vg-screen="overview"] a').getAttribute("href")).toMatch(/overview-dark-1440\.png$/);
    click(q('#vg-panel-web [data-vg-set-size="phone"]'));
    expect(g.root.dataset.vgSize).toBe("phone");
    expect(q('[data-vg-screen="overview"] a').getAttribute("href")).toMatch(/overview-dark-390\.png$/);
    // A shot whose name gives no theme stands for both.
    click(q('#vg-panel-web [data-vg-set-size="desktop"]'));
    expect(q('[data-vg-screen="logo"] a').getAttribute("href")).toMatch(/logo\.png$/);
  });

  it("tabs show one panel, keep the chosen size where they have it, and move with the arrow keys", () => {
    const g = page("fleetlayer");
    const tabs = qa('[role="tab"]');
    click(tabs[1]);
    expect(q("#vg-panel-iphone").hidden).toBe(false);
    expect(q("#vg-panel-web").hidden).toBe(true);
    expect(tabs[1].getAttribute("aria-selected")).toBe("true");
    expect(tabs[0].tabIndex).toBe(-1);
    expect(g.root.dataset.vgSize).toBe("phone"); // the iPhone tab has only phone shots
    key(tabs[1], "ArrowRight");
    expect(q("#vg-panel-mac-approver").hidden).toBe(false);
    expect(document.activeElement).toBe(tabs[2]);
    expect(g.root.dataset.vgSize).toBe("desktop"); // back to the chosen size
    key(tabs[2], "ArrowRight");
    expect(q("#vg-panel-web").hidden).toBe(false);
    key(tabs[0], "End");
    expect(document.activeElement).toBe(tabs[2]);
    key(tabs[2], "Home");
    expect(document.activeElement).toBe(tabs[0]);
  });

  it("opens the full-size view, steps through the cards at this size, and gives focus back on close", () => {
    page("fleetlayer");
    const box = q<HTMLDialogElement>(".vg-box");
    const link = q('[data-vg-screen="overview"] a');
    link.focus();
    expect(click(link)).toBe(false); // the link's navigation is cancelled
    expect(box.open).toBe(true);
    expect(q(".vg-box-title").textContent).toBe("Overview");
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/overview-light-1440\.png$/);
    key(q(".vg-box-view"), "ArrowRight");
    expect(q(".vg-box-title").textContent).toBe("Access");
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Logo"); // the phone-only screen is skipped at desktop size
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Status");
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Overview");
    click(q('.vg-box [data-vg-set-theme="dark"]'));
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/overview-dark-1440\.png$/);
    click(q(".vg-box [data-vg-close]"));
    expect(box.open).toBe(false);
    expect(document.activeElement).toBe(link);
  });

  it("offers only the sizes the open screen has, and steps on from a screen outside the list", () => {
    const g = page("fleetlayer");
    click(q('[data-vg-screen="access"] a'));
    const phone = q('.vg-box [data-vg-set-size="phone"]');
    expect(q(".vg-box-sizes").hidden).toBe(true); // Access is desktop only
    g.open("pages-edit-preview"); // phone only: the gallery switches to phone to show it
    expect(g.root.dataset.vgSize).toBe("phone");
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/pages-edit-preview-light-390\.png$/);
    g.open("overview");
    expect(q(".vg-box-sizes").hidden).toBe(false);
    expect(phone.hidden).toBe(false);
  });

  it("gives the full-size image the image's own size, not the thumbnail's", () => {
    page("fleetlayer");
    click(q('[data-vg-screen="access"] a'));
    const big = q<HTMLImageElement>(".vg-box-view img");
    expect([big.getAttribute("width"), big.getAttribute("height")]).toEqual(["1440", "1252"]);
  });

  it("fits one screen's worth in the full-size view whole, and lets a full-page capture scroll", () => {
    const g = page("fleetlayer");
    const view = q(".vg-box-view");
    const fits = () => view.hasAttribute("data-vg-fit");
    g.open("overview"); // 1440×900: one desktop screen
    expect(fits()).toBe(true);
    g.open("access"); // 1440×1252: a full page, taller than a desktop screen
    expect(fits()).toBe(false);
    g.open("mac/proposal"); // a window, in a group shown whole, though taller than wide
    expect(fits()).toBe(true);
    g.setSize("phone");
    g.open("overview"); // 390×844: one phone screen
    expect(fits()).toBe(true);
    g.open("ios/sessions"); // 1206×2622, a phone's own screenshot
    expect(fits()).toBe(true);
    g.close();
    document.body.innerHTML = `<main>${golden("fleetlayer").replace('width="390" height="844"', 'width="390" height="2400"')}</main>`;
    const tall = hydrate(document.querySelector("main")!);
    tall.setSize("phone");
    tall.open("overview"); // 390×2400: a full-page phone capture
    expect(q(".vg-box-view").hasAttribute("data-vg-fit")).toBe(false);
  });

  it("marks the dialog too when the view fits, so its height needs no :has()", () => {
    const g = page("fleetlayer");
    g.open("overview");
    expect(q(".vg-box").hasAttribute("data-vg-fit")).toBe(true);
    g.open("access");
    expect(q(".vg-box").hasAttribute("data-vg-fit")).toBe(false);
  });

  it("stops the page behind an open full-size view from scrolling, and gives it back on close", () => {
    const html = document.documentElement;
    html.style.overflow = "clip";
    const g = page("fleetlayer");
    g.open("overview");
    expect(html.style.overflow).toBe("hidden");
    g.open("access"); // stepping doesn't lock twice
    g.close();
    expect(html.style.overflow).toBe("clip");
    expect(html.style.getPropertyValue("scrollbar-gutter")).toBe("");
    g.open("overview");
    g.destroy();
    expect(html.style.overflow).toBe("clip");
    html.style.overflow = "";
    const css = readFileSync(join(import.meta.dirname, "../src/gallery.css"), "utf8");
    expect(css).toMatch(/\.vg-box-view \{[^}]*overscroll-behavior: contain;/);
  });

  it("shows an image's description when it can't load", () => {
    page("fleetlayer");
    const img = q<HTMLImageElement>('[data-vg-screen="overview"] img');
    img.dispatchEvent(new Event("error"));
    const missing = q('[data-vg-screen="overview"] .vg-missing');
    expect(missing.textContent).toBe("Overview, desktop, light");
    expect(missing.getAttribute("data-vg-size")).toBe("desktop");
  });

  it("destroy removes its listeners", () => {
    const g = page("fleetlayer");
    g.destroy();
    click(q('#vg-panel-web [data-vg-set-theme="dark"]'));
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("uses the 2x copy in the full-size view", () => {
    page("visualci");
    click(q('[data-vg-screen="screenshots/app/account"] a'));
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("srcset")).toMatch(/1440-light\.png 1x, .*1440-light-2x\.png 2x$/);
  });

  it("leaves a modified click, and a browser without <dialog>, to the link", () => {
    page("fleetlayer");
    const link = q('[data-vg-screen="overview"] a');
    expect(click(link, { metaKey: true })).toBe(true);
    expect(q<HTMLDialogElement>(".vg-box").open).toBe(false);
    // @ts-expect-error removing the method, as in Safari before 15.4
    delete HTMLDialogElement.prototype.showModal;
    expect(click(link)).toBe(true);
  });

  it("follows the page's theme when it has no theme buttons", async () => {
    document.documentElement.dataset.theme = "dark";
    const g = page("page-theme");
    expect(qa("[data-vg-set-theme]")).toHaveLength(0);
    expect(g.root.dataset.vgTheme).toBe("dark");
    document.documentElement.dataset.theme = "light";
    await new Promise((r) => setTimeout(r, 0)); // the MutationObserver's callback
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("opens a screen by key on its own tab", () => {
    const g = page("fleetlayer");
    g.open("ios/approval");
    expect(q("#vg-panel-iphone").hidden).toBe(false);
    expect(q(".vg-box-title").textContent).toBe("Approval");
    expect(() => g.open("nope")).toThrow(/no screen/);
  });

  it("hydrates once", () => {
    const g = page("fleetlayer");
    expect(hydrate(document.querySelector("main")!)).toBe(g);
    expect(() => hydrate(document.createElement("div"))).toThrow(/no gallery markup/);
  });

  it("strip: scroll buttons and the full-size view", () => {
    const g = page("strip");
    expect(g.root.dataset.vgSize).toBe("desktop");
    const track = q(".vg-track");
    const scrollBy = vi.fn();
    track.scrollBy = scrollBy as never;
    click(q('[data-vg-scroll="1"]'));
    expect(scrollBy).toHaveBeenCalledOnce();
    click(q('[data-vg-screen="screenshots/signing"] a'));
    expect(q(".vg-box-title").textContent).toBe("Signing");
    expect(qa(".vg-box [data-vg-set-size]")).toHaveLength(0);
  });
});

const ok = (body: string) => async () => new Response(body, { status: 200 });

describe("load and mount", () => {
  it("mount renders into an empty element and hydrates it", async () => {
    document.body.innerHTML = '<div id="g"></div>';
    const g = await mount(q("#g"), { manifest: "https://x/m.json", fetch: ok(manifest("visualci")) });
    // The golden markup, hydrated.
    const expected = document.createElement("div");
    expected.innerHTML = golden("visualci");
    expect(qa("#g .vg-card").map((c) => c.dataset.vgScreen)).toEqual(
      [...expected.querySelectorAll<HTMLElement>(".vg-card")].map((c) => c.dataset.vgScreen),
    );
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("load fails, naming the URL, when the manifest can't be read, after its attempts", async () => {
    const fetch = vi.fn(async () => new Response("down", { status: 503 }));
    await expect(load({ manifest: "https://x/m.json", fetch, attempts: 2 })).rejects.toThrow(
      "The screenshots gallery couldn't read https://x/m.json: HTTP 503",
    );
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("load fails at once when the manifest has nothing to show", async () => {
    const fetch = vi.fn(ok('{"groups":[]}'));
    await expect(load({ manifest: "https://x/m.json", fetch })).rejects.toThrow(/can't show https:\/\/x\/m\.json/);
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("mounting again replaces the gallery and drops the old one's listeners", async () => {
    document.body.innerHTML = '<div id="g"></div>';
    const opts = { manifest: "https://x/m.json", fetch: ok(manifest("visualci")) };
    const first = await mount(q("#g"), opts);
    const second = await mount(q("#g"), opts);
    expect(second).not.toBe(first);
    expect(qa("#g [data-vg]")).toHaveLength(1);
  });

  it("mount says so in the element when it can't load", async () => {
    document.body.innerHTML = '<div id="g"></div>';
    await expect(
      mount(q("#g"), { manifest: "https://x/m.json", attempts: 1, fetch: async () => new Response("", { status: 500 }) }),
    ).rejects.toThrow();
    expect(q("#g").textContent).toBe("The screenshots couldn't be loaded.");
  });
});
