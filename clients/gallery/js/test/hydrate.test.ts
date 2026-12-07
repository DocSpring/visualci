// @vitest-environment jsdom
// The behaviour on top of the contract's markup: theme and size for the whole gallery, tabs, the full-size view,
// following the page's theme, and mount() rendering into an empty element.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hydrate, load, mount } from "../src/index.js";
import type { Env } from "../src/preload.js";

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
const pressed = (s: string) =>
  qa(s)
    .filter((b) => b.getAttribute("aria-pressed") === "true")
    .map((b) => b.textContent);

describe("hydrate", () => {
  it("starts in the reader's theme at desktop size, and marks the buttons", () => {
    media["(prefers-color-scheme: dark)"] = true;
    const g = page("fleetlayer");
    expect(g.root.dataset.vgTheme).toBe("dark");
    expect(g.root.dataset.vgSize).toBe("desktop");
    expect(pressed("#vg-panel-web [data-vg-dim=theme] [data-vg-set]")).toEqual(["Dark"]);
    expect(pressed("#vg-panel-web [data-vg-dim=size] [data-vg-set]")).toEqual(["Desktop"]);
  });

  it("starts at phone size on a narrow screen", () => {
    media["(max-width: 47.99rem)"] = true;
    expect(page("fleetlayer").root.dataset.vgSize).toBe("phone");
  });

  it("switches theme and size for every card, and each card links to the image it shows", () => {
    const g = page("fleetlayer");
    click(q("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(g.root.dataset.vgTheme).toBe("dark");
    expect(q('[data-vg-screen="overview"] a').getAttribute("href")).toMatch(/overview-dark-1440\.png$/);
    click(q("#vg-panel-web [data-vg-dim=size] [data-vg-set=phone]"));
    expect(g.root.dataset.vgSize).toBe("phone");
    expect(q('[data-vg-screen="overview"] a').getAttribute("href")).toMatch(/overview-dark-390\.png$/);
    // A shot whose name gives no theme stands for both.
    click(q("#vg-panel-web [data-vg-dim=size] [data-vg-set=desktop]"));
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
    // The dialog itself has the focus, not a switch (a tap would show the switch's focus ring).
    expect(document.activeElement).toBe(box);
    expect(box.querySelector(":focus")).toBe(null);
    // The title is announced as the reader steps, and the view, which scrolls, takes the keyboard's focus.
    expect(q(".vg-box-title").getAttribute("aria-live")).toBe("polite");
    expect(q(".vg-box-view").tabIndex).toBe(0);
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/overview-light-1440\.png$/);
    key(q(".vg-box-view"), "ArrowRight");
    expect(q(".vg-box-title").textContent).toBe("Access");
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Logo"); // the phone-only screen is skipped at desktop size
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Status");
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Overview");
    click(q(".vg-box [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/overview-dark-1440\.png$/);
    click(q(".vg-box [data-vg-close]"));
    expect(box.open).toBe(false);
    expect(document.activeElement).toBe(link);
  });

  it("offers only the sizes the open screen has, and steps on from a screen outside the list", () => {
    const g = page("fleetlayer");
    click(q('[data-vg-screen="access"] a'));
    const phone = q(".vg-box [data-vg-dim=size] [data-vg-set=phone]");
    expect(q(".vg-box [data-vg-dim=size]").hidden).toBe(true); // Access is desktop only
    g.open("pages-edit-preview"); // phone only: the view shows its phone shot, and the choice stays desktop
    expect(g.root.dataset.vgSize).toBe("desktop");
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/pages-edit-preview-light-390\.png$/);
    g.open("overview");
    expect(q(".vg-box [data-vg-dim=size]").hidden).toBe(false);
    expect(phone.hidden).toBe(false);
  });

  it("gives the full-size image the image's own size, not the thumbnail's", () => {
    page("fleetlayer");
    click(q('[data-vg-screen="access"] a'));
    const big = q<HTMLImageElement>(".vg-box-view img");
    expect([big.getAttribute("width"), big.getAttribute("height")]).toEqual(["1440", "1252"]);
  });

  it("opens every image whole in the full-size view, a full-page capture too, and marks the dialog", () => {
    const g = page("fleetlayer");
    const fits = () => q(".vg-box-view").hasAttribute("data-vg-fit") && q(".vg-box").hasAttribute("data-vg-fit");
    g.open("overview"); // 1440×900: one desktop screen
    expect(fits()).toBe(true);
    g.open("access"); // 1440×1252: a full page, taller than a desktop screen (read by zooming in)
    expect(fits()).toBe(true);
    g.open("mac/proposal"); // a window, in a group shown whole
    expect(fits()).toBe(true);
    g.setSize("phone");
    g.open("ios/sessions"); // 1206×2622, a phone's own screenshot
    expect(fits()).toBe(true);
    g.close();
    document.body.innerHTML = `<main>${golden("fleetlayer").replace('width="390" height="844"', 'width="390" height="2400"')}</main>`;
    const tall = hydrate(document.querySelector("main")!);
    tall.setSize("phone");
    tall.open("overview"); // 390×2400: a full-page phone capture
    expect(fits()).toBe(true);
  });

  it("stops the page behind an open full-size view from scrolling, and gives it back on close", () => {
    const html = document.documentElement;
    html.style.overflow = "clip";
    const g = page("fleetlayer");
    document.body.setAttribute("style", "color: red");
    const scrolls: number[][] = [];
    vi.stubGlobal("scrollY", 640);
    vi.stubGlobal("scrollTo", (x: number, y: number) => scrolls.push([x, y]));
    g.open("overview");
    expect(html.style.overflow).toBe("hidden");
    // The body is fixed where the page was, which also stops a touch scroll in iOS Safari.
    expect(document.body.style.position).toBe("fixed");
    expect(document.body.style.top).toBe("-640px");
    g.open("access"); // stepping doesn't lock twice
    g.close();
    expect(html.style.overflow).toBe("clip");
    expect(html.style.getPropertyValue("scrollbar-gutter")).toBe("");
    expect(document.body.getAttribute("style")).toBe("color: red");
    expect(scrolls).toEqual([[0, 640]]);
    document.body.removeAttribute("style");
    g.open("overview");
    g.destroy();
    expect(html.style.overflow).toBe("clip");
    html.style.overflow = "";
    const css = readFileSync(join(import.meta.dirname, "../src/gallery-view.css"), "utf8");
    expect(css).toMatch(/\.vg-box-view \{[^}]*overscroll-behavior: contain;/);
    expect(css).toMatch(/\.vg-box \{[^}]*overscroll-behavior: contain;/);
  });

  it("shows an image's description when it can't load", () => {
    page("fleetlayer");
    const img = q<HTMLImageElement>('[data-vg-screen="overview"] img');
    img.dispatchEvent(new Event("error"));
    const missing = q('[data-vg-screen="overview"] .vg-missing');
    expect(missing.textContent).toBe("Overview, Light, Desktop");
    expect(missing.getAttribute("data-vg-for")).toBe("light.desktop");
    expect(missing.hasAttribute("data-vg-shown")).toBe(true);
  });

  it("destroy removes its listeners", () => {
    const g = page("fleetlayer");
    g.destroy();
    click(q("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("uses the 2x copy in the full-size view", () => {
    page("visualci");
    click(q('[data-vg-screen="screenshots/app/account"] a'));
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("srcset")).toMatch(
      /1440-light\.png 1x, .*1440-light-2x\.png 2x$/,
    );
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
    expect(qa("[data-vg-dim=theme] [data-vg-set]")).toHaveLength(0);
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
    expect(qa(".vg-box [data-vg-dim=size] [data-vg-set]")).toHaveLength(0);
  });
});

describe("deep links", () => {
  function linked(name: string, hash = "") {
    history.replaceState(null, "", "/page" + hash);
    document.body.innerHTML = `<main>${golden(name).replace("<section ", "<section data-vg-links ")}</main>`;
    return hydrate(document.querySelector("main")!);
  }
  afterEach(() => history.replaceState(null, "", "/page"));

  it("leave the URL alone without data-vg-links", () => {
    history.replaceState(null, "", "/page#vg/iphone/ios/approval");
    const g = page("fleetlayer");
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.querySelector<HTMLDialogElement>(".vg-box")!.open).toBe(false);
    click(q("#vg-tab-mac-approver"));
    expect(location.hash).toBe("#vg/iphone/ios/approval");
  });

  it("don't touch the URL until the reader changes something", () => {
    linked("fleetlayer");
    expect(location.hash).toBe("");
  });

  it("name the tab, the open screen and the chosen values as the reader goes", () => {
    linked("fleetlayer");
    click(q("#vg-tab-iphone"));
    expect(location.hash).toBe("#vg/iphone?theme=light&size=desktop");
    click(q("#vg-panel-iphone [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(location.hash).toBe("#vg/iphone?theme=dark&size=desktop");
    click(q('#vg-panel-iphone [data-vg-screen="ios/approval"] a'));
    expect(location.hash).toBe("#vg/iphone/ios/approval?theme=dark&size=desktop");
    click(q(".vg-box [data-vg-close]"));
    expect(location.hash).toBe("#vg/iphone?theme=dark&size=desktop");
  });

  it("open what the hash names on load, and again when it changes", () => {
    const g = linked("fleetlayer", "#vg/iphone/ios/approval?theme=dark");
    expect(q("#vg-panel-iphone").hidden).toBe(false);
    expect(g.root.dataset.vgTheme).toBe("dark");
    expect(q(".vg-box-title").textContent).toBe("Approval");
    history.replaceState(null, "", "/page#vg/web?theme=light");
    dispatchEvent(new HashChangeEvent("hashchange"));
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.querySelector<HTMLDialogElement>(".vg-box")!.open).toBe(false);
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("ignore what they don't know, and another gallery's hash", () => {
    const g = linked("fleetlayer", "#vg/nope/nothing?theme=purple&plan=pro&%E0%A4%A");
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.dataset.vgTheme).toBe("light");
    expect(g.root.querySelector<HTMLDialogElement>(".vg-box")!.open).toBe(false);
    linked("fleetlayer", "#other/iphone");
    expect(q("#vg-panel-web").hidden).toBe(false);
  });

  it("leave the theme out when the gallery follows the page", () => {
    linked("strip", "#vg/screenshots/signing?theme=dark");
    expect(q(".vg-box-title").textContent).toBe("Signing");
    expect(document.querySelector("[data-vg]")!.getAttribute("data-vg-theme")).toBe("light");
    click(q(".vg-box [data-vg-close]"));
    expect(location.hash).toBe("#vg");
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
      mount(q("#g"), {
        manifest: "https://x/m.json",
        attempts: 1,
        fetch: async () => new Response("", { status: 500 }),
      }),
    ).rejects.toThrow();
    expect(q("#g").textContent).toBe("The screenshots couldn't be loaded.");
  });

  it("mount says an extension may be blocking it when the request gets no answer", async () => {
    document.body.innerHTML = '<div id="g"></div>';
    const blocked = mount(q("#g"), {
      manifest: "https://x/m.json",
      attempts: 1,
      fetch: async () => {
        throw new TypeError("Failed to fetch");
      },
    });
    await expect(blocked).rejects.toThrow("The screenshots gallery couldn't read https://x/m.json: Failed to fetch");
    expect(q("#g").textContent).toBe(
      "The screenshots couldn't be loaded. A browser extension, such as an ad blocker, may be blocking them.",
    );
  });
});

/** A loader that records what was asked for and never finishes, with idle callbacks run at once. */
function recorder() {
  const asked: { url: string; high: boolean }[] = [];
  const env: Env = {
    load(url, high) {
      asked.push({ url, high });
      return { done: new Promise<boolean>(() => {}), cancel() {} };
    },
    idle: (fn) => fn(),
    timing: () => null,
    later: () => {},
  };
  const short = (u: string) => u.replace("https://app.visualci.com/g/acme/web/screenshots/app/", "");
  return { env, asked, urls: () => asked.map((a) => short(a.url)) };
}
/** `preload: "markup"` leaves it to the markup's data-vg-preload. */
function preloadPage(name: string, preload: object | boolean | "markup" = { parallel: 100 }) {
  document.body.innerHTML = `<main>${golden(name)}</main>`;
  const r = recorder();
  const opts = preload === "markup" ? {} : { preload: preload as never };
  const g = hydrate(document.querySelector("main")!, { ...opts, env: r.env });
  return { g, ...r };
}

describe("preloading", () => {
  beforeEach(() => {
    // Every card in the viewport, so every shown card is above the fold.
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      top: 0,
      bottom: 100,
      left: 0,
      right: 100,
    } as DOMRect);
    vi.stubGlobal("devicePixelRatio", 1);
  });
  afterEach(() => vi.restoreAllMocks());

  it("starts once the page has loaded: the shown tab's thumbnails, the other tab's, then the other theme", () => {
    const { urls, asked } = preloadPage("visualci");
    expect(urls().slice(0, 5)).toEqual([
      "account/1440-light.png",
      "billing/free/1440-light.png",
      "build_detail/1440-light.png",
      "account/390-light.png", // the phone tab has one screen
      "account/1440-dark.png",
    ]);
    expect(urls()).toContain("account/1440-dark.png");
    expect(asked.every((a) => !a.high)).toBe(true);
  });

  it('is off with data-vg-preload="off", or with preload: false', () => {
    expect(preloadPage("preload-off", "markup").asked).toEqual([]);
    expect(preloadPage("visualci", false).asked).toEqual([]);
  });

  it("follows the markup's caps", () => {
    // fold=250 count=100 bytes=20000000 parallel=4: four at once.
    const { asked } = preloadPage("thumbs", "markup");
    expect(asked).toHaveLength(4);
  });

  it("with Save-Data, takes only the shown tab's thumbnails", () => {
    vi.stubGlobal("navigator", { ...navigator, connection: { saveData: true } });
    const { urls } = preloadPage("visualci");
    expect(urls()).toEqual(["account/1440-light.png", "billing/free/1440-light.png", "build_detail/1440-light.png"]);
  });

  it("a tab the reader opens jumps ahead at high priority", () => {
    const { asked } = preloadPage("visualci", { parallel: 100, count: 0, fold: 1 });
    asked.length = 0;
    click(q("#vg-tab-phone"));
    // The phone tab's own thumbnails were already loading; what's new comes at high priority.
    expect(asked.every((a) => a.high)).toBe(true);
  });

  it("the full-size view asks for the screens either side, the next first", () => {
    const { g, asked, urls } = preloadPage("visualci", { parallel: 100, count: 0, fold: 0 });
    asked.length = 0;
    g.open("screenshots/app/billing/free");
    expect(urls()).toEqual(["build_detail/1440-light.png", "account/1440-light.png"]);
  });

  it("with thumbnails: cards show them, the full-size view and the link show the original, preloading uses real bytes", () => {
    const { g, urls } = preloadPage("thumbs", { parallel: 100 });
    const img = q<HTMLImageElement>('#vg-panel-app .vg-card img[data-vg-for~="light.desktop"]');
    expect(img.getAttribute("src")).toMatch(/billing\/1440-light\.thumb\.webp$/);
    expect(q("#vg-panel-app .vg-card a").getAttribute("href")).toMatch(/billing\/1440-light\.png$/);
    expect(urls().slice(0, 2)).toEqual(["billing/1440-light.thumb.webp", "usage/1440-light.thumb.webp"]);
    // Full-size images come last, the originals behind the thumbnails.
    expect(urls()).toContain("billing/1440-light.png");
    g.open("screenshots/app/billing");
    expect(q<HTMLImageElement>(".vg-box-view img").getAttribute("src")).toMatch(/billing\/1440-light\.png$/);
  });

  it("with Save-Data, the full-size view and hovering a tab preload nothing more", () => {
    vi.stubGlobal("navigator", { ...navigator, connection: { saveData: true } });
    const { g, asked } = preloadPage("visualci");
    asked.length = 0;
    q("#vg-tab-phone").dispatchEvent(new Event("pointerover", { bubbles: true }));
    g.open("screenshots/app/billing/free");
    expect(asked).toEqual([]);
  });

  it("hovering a tab doesn't cancel the tab the reader just opened", () => {
    const { asked } = preloadPage("visualci", { parallel: 100, count: 0, fold: 0 });
    click(q("#vg-tab-phone"));
    const opened = asked.length;
    q("#vg-tab-app").dispatchEvent(new Event("pointerover", { bubbles: true }));
    expect(asked.length).toBeGreaterThanOrEqual(opened);
  });

  it("a parallel cap of 0 is raised to 1, so the reader's own requests still run", () => {
    const { asked } = preloadPage("visualci", { parallel: 0 });
    expect(asked).toHaveLength(1);
  });
});

describe("dimensions", () => {
  const combo = () => q<HTMLButtonElement>("#vg-panel-web .vg-combo-button");
  const list = () => q("#vg-panel-web .vg-combo-list");
  const href = (key: string) => q(`#vg-panel-web [data-vg-screen="${key}"] a`).getAttribute("href");

  it("switches a site's own dimension, and a card without the value shows its first", () => {
    page("dimensions");
    expect(href("pricing")).toMatch(/pricing-light-en-1440\.png$/);
    click(combo());
    expect(list().hidden).toBe(false);
    expect(combo().getAttribute("aria-expanded")).toBe("true");
    click(q('#vg-panel-web [role="option"][data-vg-set=ja]'));
    expect(list().hidden).toBe(true);
    expect(combo().textContent).toBe("日本語");
    expect(q('#vg-panel-web [role="option"][data-vg-set=ja]').getAttribute("aria-selected")).toBe("true");
    expect(href("pricing")).toMatch(/pricing-light-ja-1440\.png$/);
    expect(href("settings")).toMatch(/settings-en-1440\.png$/); // no Japanese: its first language
    expect(href("home")).toMatch(/home\/light-1440\.png$/); // no language: every one
  });

  it("follows the select-only combobox pattern from the keyboard", () => {
    page("dimensions");
    const b = combo();
    b.focus();
    key(b, "ArrowDown");
    expect(list().hidden).toBe(false);
    expect(b.getAttribute("aria-activedescendant")).toBe("vg-panel-web--lang--en");
    key(b, "ArrowDown");
    key(b, "ArrowDown");
    expect(b.getAttribute("aria-activedescendant")).toBe("vg-panel-web--lang--de");
    key(b, "Escape");
    expect(list().hidden).toBe(true);
    expect(href("pricing")).toMatch(/-en-1440\.png$/); // Escape chooses nothing
    key(b, "End");
    expect(b.getAttribute("aria-activedescendant")).toBe("vg-panel-web--lang--ja");
    key(b, "Home");
    key(b, "f"); // typing goes to the option that starts with it
    expect(b.getAttribute("aria-activedescendant")).toBe("vg-panel-web--lang--fr");
    key(b, "Enter");
    expect(list().hidden).toBe(true);
    expect(href("pricing")).toMatch(/pricing-light-fr-1440\.png$/);
  });

  it("hides a card without the chosen size, a third theme included", () => {
    page("dimensions");
    click(q("#vg-panel-web [data-vg-dim=theme] [data-vg-set=high-contrast]"));
    expect(href("home")).toMatch(/home\/high-contrast-1440\.png$/);
    click(q("#vg-panel-web [data-vg-dim=size] [data-vg-set=tablet]"));
    expect(q('#vg-panel-web [data-vg-screen="pricing"]').hasAttribute("data-vg-off")).toBe(true);
    expect(q("#vg-panel-web").getAttribute("data-vg-shape")).toBe("portrait");
    expect(href("home")).toMatch(/home\/high-contrast-820\.png$/);
    // The Docs tab has only light and dark and only desktop: it shows its own first, keeping the choice.
    click(qa('[role="tab"]')[1]);
    expect(q('#vg-panel-docs [data-vg-screen="docs/start"] a').getAttribute("href")).toMatch(
      /docs\/start\/light-en-1440\.png$/,
    );
    click(qa('[role="tab"]')[0]);
    expect(href("home")).toMatch(/home\/high-contrast-820\.png$/);
  });

  it("starts at the last portrait size on a narrow screen", () => {
    media["(max-width: 47.99rem)"] = true;
    expect(page("dimensions").root.dataset.vgSize).toBe("phone");
  });

  it("follows a page theme the gallery has, beyond light and dark", () => {
    document.documentElement.setAttribute("data-theme", "high-contrast");
    expect(page("dimensions").root.dataset.vgTheme).toBe("high-contrast");
  });

  it("a strip's card shows the theme and value its group has, not a blank card", () => {
    page("strip-themes");
    const shown = (key: string) => q(`[data-vg-screen="${key}"] img[data-vg-shown=""]`).getAttribute("src");
    expect(shown("mac/menu")).toMatch(/mac\/menu-dark\.png$/); // the strip is light; the Mac group is dark only
    expect(shown("docs/start")).toMatch(/docs\/start-light-fr-1440\.png$/); // English chosen; Docs is French only
  });
});

describe("search, zoom and New badges", () => {
  const search = (text: string) => {
    const input = q<HTMLInputElement>(".vg-search-input");
    input.value = text;
    input.dispatchEvent(new Event("input"));
  };
  const shownCards = () =>
    Array.from(document.querySelectorAll<HTMLElement>(".vg-panel:not([hidden]) .vg-card"))
      .filter((c) => !c.hasAttribute("data-vg-unmatched") && !c.hasAttribute("data-vg-off"))
      .map((c) => c.dataset.vgScreen);

  it("filter cards by title and caption across tabs, ignoring case and accents", () => {
    page("extras");
    search("INVOICES");
    expect(shownCards()).toEqual(["billing"]);
    expect(q("#vg-tab-phone").hidden).toBe(true);
    search("inbóx");
    // The shown tab has no match: the first tab that has one is shown.
    expect(q("#vg-panel-phone").hidden).toBe(false);
    expect(q("#vg-tab-app").hidden).toBe(true);
    expect(shownCards()).toEqual(["inbox"]);
    expect(q(".vg-empty").hidden).toBe(true);
    search("nothing like it");
    expect(q(".vg-empty").hidden).toBe(false);
    search("");
    expect(q("#vg-tab-app").hidden).toBe(false);
    expect(q("#vg-tab-phone").hidden).toBe(false);
    expect(q(".vg-empty").hidden).toBe(true);
    expect(shownCards()).toEqual(["inbox"]);
  });

  it("arrow keys skip the tabs the search hides", () => {
    page("extras");
    search("INVOICES");
    const app = q("#vg-tab-app");
    key(app, "ArrowRight");
    expect(app.getAttribute("aria-selected")).toBe("true");
    expect(q("#vg-panel-phone").hidden).toBe(true);
    key(app, "End");
    expect(app.getAttribute("aria-selected")).toBe("true");
  });

  it("puts the empty state's words in after it shows, so a screen reader announces it", () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      page("extras");
      const empty = q(".vg-empty");
      const words = empty.textContent;
      search("nothing like it");
      expect(empty.hidden).toBe(false);
      expect(empty.textContent).toBe("");
      vi.advanceTimersByTime(200);
      expect(empty.textContent).toBe(words);
      search("nothing like it either"); // still showing: left as it is
      expect(empty.textContent).toBe(words);
      // Destroyed before the words are back, the markup keeps them for the next hydrate().
      search("");
      search("nothing");
      expect(empty.textContent).toBe("");
      hydrate(document.querySelector("main")!).destroy();
      expect(empty.textContent).toBe(words);
    } finally {
      vi.useRealTimers();
    }
  });

  it("step only through the screens the search shows", () => {
    page("extras");
    search("home");
    click(q('[data-vg-screen="home"] a'));
    click(q('.vg-box [data-vg-step="1"]'));
    expect(q(".vg-box-title").textContent).toBe("Home");
  });

  it("show a New badge only within its window, decided in the browser", () => {
    vi.useFakeTimers({ now: new Date("2026-12-10T00:00:00Z"), toFake: ["Date"] });
    try {
      page("extras");
      expect(q('[data-vg-screen="home"] .vg-new').hidden).toBe(false);
      expect(q('[data-vg-screen="inbox"] .vg-new').hidden).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("zoom with the keys and reset on the next screen; never with data-vg-zoom=off", () => {
    page("visualci");
    const first = document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!;
    click(first);
    const view = q(".vg-box-view");
    const key = (k: string) =>
      view.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    key("+");
    expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
    expect(view.querySelector("img")!.style.width).not.toBe("");
    key("0");
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    // Zoomed in, the arrow keys pan the image rather than stepping to the next screen.
    key("+");
    const title = q(".vg-box-title").textContent;
    const right = new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true });
    view.dispatchEvent(right);
    expect(right.defaultPrevented).toBe(true);
    expect(q(".vg-box-title").textContent).toBe(title);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
    click(q('.vg-box [data-vg-step="1"]'));
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);

    page("extras");
    click(q('[data-vg-screen="home"] a'));
    q(".vg-box-view").dispatchEvent(new KeyboardEvent("keydown", { key: "+", bubbles: true }));
    expect(q(".vg-box-view").hasAttribute("data-vg-zoomed")).toBe(false);
  });

  it("pinch with two fingers: the browser keeps out, the zoom follows the gesture and lands when a finger lifts", () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const view = q(".vg-box-view");
    const img = view.querySelector("img")!;
    // jsdom has no Touch constructor: an event with the touch lists the handlers read.
    const touch = (type: string, pts: [number, number][]) => {
      const list = pts.map(([clientX, clientY], i) => ({ identifier: i, target: view, clientX, clientY }));
      const e = new Event(type, { bubbles: true, cancelable: true });
      for (const k of ["touches", "targetTouches", "changedTouches"]) Object.defineProperty(e, k, { value: list });
      view.dispatchEvent(e);
      return e;
    };
    // One finger is the browser's (it scrolls the view).
    expect(touch("touchstart", [[100, 100]]).defaultPrevented).toBe(false);
    expect(
      touch("touchstart", [
        [100, 100],
        [140, 100],
      ]).defaultPrevented,
    ).toBe(true);
    // Fingers 40 px apart moving to 160: four times the zoom, shown by a transform until a finger lifts.
    expect(
      touch("touchmove", [
        [40, 100],
        [200, 100],
      ]).defaultPrevented,
    ).toBe(true);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    touch("touchend", [[40, 100]]);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
    expect(img.style.width).toBe(`${Number(img.getAttribute("width")) * 4}px`);
    expect(img.style.transform).toBe("");
    // Back in: the same motion the other way, from where this gesture starts; it never goes below 1 or above 8.
    touch("touchstart", [
      [40, 100],
      [200, 100],
    ]);
    touch("touchmove", [
      [110, 100],
      [130, 100],
    ]);
    touch("touchend", []);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    expect(img.style.width).toBe("");
    touch("touchstart", [
      [100, 100],
      [101, 100],
    ]);
    touch("touchmove", [
      [0, 100],
      [400, 100],
    ]);
    touch("touchend", []);
    expect(img.style.width).toBe(`${Number(img.getAttribute("width")) * 8}px`);
  });

  it("pinch with one finger on the image and one on the space around it", () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const view = q(".vg-box-view");
    const img = view.querySelector("img")!;
    // Each finger's target is where it came down; targetTouches lists only those on the element the event is for.
    const touch = (type: string, pts: [number, number, Element][], on: Element) => {
      const list = pts.map(([clientX, clientY, target], i) => ({ identifier: i, target, clientX, clientY }));
      const e = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(e, "touches", { value: list });
      Object.defineProperty(e, "targetTouches", { value: list.filter((t) => t.target === on) });
      Object.defineProperty(e, "changedTouches", { value: list });
      on.dispatchEvent(e);
      return e;
    };
    expect(
      touch(
        "touchstart",
        [
          [100, 100, img],
          [140, 100, view],
        ],
        img,
      ).defaultPrevented,
    ).toBe(true);
    touch(
      "touchmove",
      [
        [40, 100, img],
        [200, 100, view],
      ],
      img,
    );
    touch("touchend", [[40, 100, img]], img);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
    expect(img.style.width).toBe(`${Number(img.getAttribute("width")) * 4}px`);
  });

  it("double tap: in to 2.5 and back out; slow taps, far-apart taps and a tap before a pinch don't count", () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const view = q(".vg-box-view");
    const img = view.querySelector("img")!;
    const full = Number(img.getAttribute("width"));
    let now = 1000;
    const touch = (type: string, pts: [number, number][], at: number) => {
      const list = pts.map(([clientX, clientY], i) => ({ identifier: i, target: view, clientX, clientY }));
      const e = new Event(type, { bubbles: true, cancelable: true });
      for (const k of ["touches", "targetTouches", "changedTouches"]) Object.defineProperty(e, k, { value: list });
      Object.defineProperty(e, "timeStamp", { value: at });
      view.dispatchEvent(e);
      return e;
    };
    /** A tap at (x, y) `gap` ms after the last one ended; returns its touchend. */
    const tap = (x: number, y: number, gap: number) => {
      now += gap;
      touch("touchstart", [[x, y]], now);
      now += 50;
      return touch("touchend", [], now);
    };
    // The first tap is left to the browser (no wait, no cancel); the second, quickly and nearby, zooms.
    expect(tap(100, 100, 1000).defaultPrevented).toBe(false);
    expect(tap(105, 102, 150).defaultPrevented).toBe(true);
    expect(img.style.width).toBe(`${full * 2.5}px`);
    tap(100, 100, 1000);
    tap(100, 100, 150);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    // Too slow, too far apart: nothing.
    tap(100, 100, 1000);
    expect(tap(100, 100, 450).defaultPrevented).toBe(false);
    tap(100, 100, 1000);
    tap(180, 100, 150);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    // A tap, then a pinch: the pinch.
    tap(100, 100, 1000);
    now += 100;
    touch("touchstart", [[100, 100]], now);
    touch(
      "touchstart",
      [
        [100, 100],
        [140, 100],
      ],
      now,
    );
    touch(
      "touchmove",
      [
        [80, 100],
        [160, 100],
      ],
      now + 30,
    );
    touch("touchend", [], now + 60);
    expect(img.style.width).toBe(`${full * 2}px`);
  });

  it("zoom with ctrl-wheel about the pointer, and scroll with a plain wheel", () => {
    page("visualci");
    click(document.querySelector<HTMLElement>(".vg-panel:not([hidden]) .vg-card a")!);
    const view = q(".vg-box-view");
    const plain = new WheelEvent("wheel", { deltaY: -100, cancelable: true });
    view.dispatchEvent(plain);
    expect(plain.defaultPrevented).toBe(false);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(false);
    const pinch = new WheelEvent("wheel", { deltaY: -100, ctrlKey: true, cancelable: true });
    view.dispatchEvent(pinch);
    expect(pinch.defaultPrevented).toBe(true);
    expect(view.hasAttribute("data-vg-zoomed")).toBe(true);
  });
});

describe("versions", () => {
  // Each version's manifest: the main one's groups with the version's own image URLs.
  const main = JSON.parse(manifest("versions"));
  const versionManifest = (key: string) => {
    const m = JSON.parse(manifest("versions").replace(/\/g\/acme\/web\/(?!gallery@)/g, `/g/acme/web@${key}/`));
    m.version = { key, label: key, released_at: "2026-11-20T09:00:00+00:00" };
    if (key === "v0-9") m.groups = m.groups.filter((g: { name: string }) => g.name === "app");
    return m;
  };
  let fetched: string[] = [];
  const fetcher = (async (url: string) => {
    fetched.push(url);
    const m = url.endsWith("/web/gallery.json") ? main : url.match(/@([a-z0-9-]+)\.json$/)?.[1];
    if (m === "v2-0-0-broken") return new Response("nope", { status: 500 });
    return new Response(JSON.stringify(typeof m === "string" ? versionManifest(m) : m), { status: 200 });
  }) as unknown as typeof fetch;
  beforeEach(() => {
    fetched = [];
    history.replaceState(null, "", "/page");
  });
  afterEach(() => history.replaceState(null, "", "/page"));
  const shown = () => qa(".vg-versions [aria-selected=true]").map((o) => o.getAttribute("data-vg-set"));
  const versionPage = (fetchImpl = fetcher) => {
    document.body.innerHTML = `<main>${golden("versions")}</main>`;
    return hydrate(document.querySelector("main")!, { fetch: fetchImpl, preload: false });
  };

  it("shows another version in place, keeping the tab and the values, and writes it in the link", async () => {
    const g = versionPage();
    const root = g.root;
    click(q('[role="tab"]#vg-tab-phone'));
    click(q("#vg-panel-phone [data-vg-dim=theme] [data-vg-set=dark]"));
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--v2-1-0"));
    await vi.waitFor(() => expect(shown()).toEqual(["v2-1-0"]));
    expect(document.querySelector("[data-vg]")).toBe(root);
    expect(root.hasAttribute("data-vg-loading")).toBe(false);
    expect(fetched).toEqual(["https://app.visualci.com/g/acme/web/gallery@v2-1-0.json"]);
    expect(q("#vg-tab-phone").getAttribute("aria-selected")).toBe("true");
    expect(q('#vg-panel-phone [data-vg-screen="inbox"] a').getAttribute("href")).toBe(
      "https://app.visualci.com/g/acme/web@v2-1-0/inbox-dark-390.png",
    );
    // The options came along: the phone group's own title.
    expect(q("#vg-panel-phone .vg-group-title").textContent).toBe("Phones");
    expect(location.hash).toBe("#vg@v2-1-0/phone?theme=dark&size=desktop");

    // Back to Latest: read before, so no new request; the link drops the version.
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--latest"));
    await vi.waitFor(() => expect(shown()).toEqual(["latest"]));
    expect(location.hash).toBe("#vg/phone?theme=dark&size=desktop");
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--v2-1-0"));
    await vi.waitFor(() => expect(shown()).toEqual(["v2-1-0"]));
    expect(fetched.length).toBe(2); // Latest once, v2.1.0 once
  });

  it("drops a version still loading when the reader goes back to the one shown", async () => {
    let release: () => void = () => {};
    const slow = (async (url: string) => {
      await new Promise<void>((r) => (release = r));
      return fetcher(url);
    }) as unknown as typeof fetch;
    const g = versionPage(slow);
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--v1-0-0-build-5"));
    expect(g.root.getAttribute("aria-busy")).toBe("true");
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--latest"));
    expect(g.root.hasAttribute("aria-busy")).toBe(false);
    expect(g.root.hasAttribute("data-vg-loading")).toBe(false);
    release();
    await new Promise((r) => setTimeout(r, 50));
    expect(shown()).toEqual(["latest"]);
  });

  it("keeps the gallery as it was when a version can't be read", async () => {
    const failing = (async () => new Response("nope", { status: 500 })) as unknown as typeof fetch;
    const g = versionPage(failing);
    click(q(".vg-versions .vg-combo-button"));
    click(q("#vg-version--v2-0-0"));
    expect(g.root.getAttribute("aria-busy")).toBe("true");
    await vi.waitFor(() => expect(g.root.hasAttribute("data-vg-version-error")).toBe(true), { timeout: 8000 });
    expect(g.root.hasAttribute("data-vg-loading")).toBe(false);
    expect(g.root.hasAttribute("aria-busy")).toBe(false);
    expect(shown()).toEqual(["latest"]);
    expect(q('[data-vg-screen="home"] a').getAttribute("href")).toBe(
      "https://app.visualci.com/g/acme/web/home-light-1440.png",
    );
  }, 10000);

  it("opens the version a link names, then its tab", async () => {
    history.replaceState(null, "", "/page#vg@v0-9/app");
    versionPage();
    await vi.waitFor(() => expect(shown()).toEqual(["v0-9"]));
    // v0.9 had no phone group: no tabs, and the link keeps the version.
    expect(qa('[role="tab"]').length).toBe(0);
    expect(q('[data-vg-screen="home"] a').getAttribute("href")).toBe(
      "https://app.visualci.com/g/acme/web@v0-9/home-light-1440.png",
    );
  });

  it("goes back to the markup's version when the link names none", async () => {
    history.replaceState(null, "", "/page#vg@v2-0-0");
    versionPage();
    await vi.waitFor(() => expect(shown()).toEqual(["v2-0-0"]));
    history.replaceState(null, "", "/page#vg");
    dispatchEvent(new HashChangeEvent("hashchange"));
    await vi.waitFor(() => expect(shown()).toEqual(["latest"]));
  });
});
