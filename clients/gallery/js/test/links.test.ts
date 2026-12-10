// @vitest-environment jsdom
// The page's URL as the gallery shows it: the hash (deep links) and, in path mode, each tab's own page with its title,
// description and canonical URL.
import { afterEach, describe, expect, it, vi } from "vitest";
import { hydrate } from "../src/index.js";
import { click, golden, key, q } from "./dom.js";

describe("deep links", () => {
  function linked(name: string, hash = "") {
    history.replaceState(null, "", "/page" + hash);
    document.body.innerHTML = `<main>${golden(name)}</main>`;
    return hydrate(document.querySelector("main")!);
  }
  afterEach(() => {
    history.replaceState(null, "", "/page");
    vi.restoreAllMocks();
  });

  it("leave the URL alone with deepLinks off", () => {
    history.replaceState(null, "", "/page#vg/iphone/ios/approval");
    document.body.innerHTML = `<main>${golden("fleetlayer").replace(" data-vg-links", "")}</main>`;
    const g = hydrate(document.querySelector("main")!);
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.querySelector<HTMLDialogElement>(".vg-box")!.open).toBe(false);
    click(q("#vg-tab-mac-approver"));
    expect(location.hash).toBe("#vg/iphone/ios/approval");
  });

  it("don't touch the URL until the reader changes something", () => {
    linked("fleetlayer");
    expect(location.hash).toBe("");
  });

  it("name the tab alone, then the open screen and the values the reader changed", () => {
    linked("fleetlayer");
    click(q("#vg-tab-iphone"));
    expect(location.hash).toBe("#iphone");
    click(q("#vg-panel-iphone [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(location.hash).toBe("#vg/iphone?theme=dark");
    click(q('#vg-panel-iphone [data-vg-screen="ios/approval"] a'));
    expect(location.hash).toBe("#vg/iphone/ios/approval?theme=dark");
    click(q(".vg-box [data-vg-close]"));
    expect(location.hash).toBe("#vg/iphone?theme=dark");
    click(q("#vg-panel-iphone [data-vg-dim=theme] [data-vg-set=light]"));
    expect(location.hash).toBe("#iphone");
  });

  it("give each tab the reader chooses a history entry, except a quick run through them", () => {
    // After any real time the module has seen, so the first choice is a second clear of the last.
    let now = Date.now() + 10_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    linked("fleetlayer");
    const start = history.length;
    click(q("#vg-tab-iphone"));
    expect(history.length).toBe(start + 1);
    now += 300;
    key(q("#vg-tab-iphone"), "ArrowRight");
    expect(location.hash).toBe("#mac-approver");
    expect(history.length).toBe(start + 1);
    now += 2000;
    click(q("#vg-tab-web"));
    expect(history.length).toBe(start + 2);
    // A switch replaces the entry rather than adding one.
    click(q("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]"));
    expect(history.length).toBe(start + 2);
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

  it("open a tab a hash names by its slug alone, and go back to the start on an empty hash", () => {
    const g = linked("fleetlayer", "#mac-approver");
    expect(q("#vg-panel-mac-approver").hidden).toBe(false);
    click(q("#vg-panel-mac-approver [data-vg-dim=theme] [data-vg-set=dark]"));
    history.replaceState(null, "", "/page");
    dispatchEvent(new PopStateEvent("popstate"));
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.dataset.vgTheme).toBe("light");
  });

  it("ignore what they don't know, and another gallery's hash", () => {
    const g = linked("fleetlayer", "#vg/nope/nothing?theme=purple&plan=pro&%E0%A4%A");
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(g.root.dataset.vgTheme).toBe("light");
    expect(g.root.querySelector<HTMLDialogElement>(".vg-box")!.open).toBe(false);
    linked("fleetlayer", "#other/iphone");
    expect(q("#vg-panel-web").hidden).toBe(false);
    linked("fleetlayer", "#ipad");
    expect(q("#vg-panel-web").hidden).toBe(false);
  });

  it("work the same where the page can't change its URL (about:blank, a sandboxed frame)", () => {
    linked("fleetlayer");
    vi.spyOn(history, "pushState").mockImplementation(() => {
      throw new DOMException("refused", "SecurityError");
    });
    vi.spyOn(history, "replaceState").mockImplementation(() => {
      throw new DOMException("refused", "SecurityError");
    });
    click(q("#vg-tab-iphone"));
    click(q('#vg-panel-iphone [data-vg-screen="ios/approval"] a'));
    expect(q("#vg-panel-iphone").hidden).toBe(false);
    expect(q(".vg-box-title").textContent).toBe("Approval");
    vi.restoreAllMocks();
  });

  it("leave the theme out when the gallery follows the page", () => {
    linked("strip", "#vg/screenshots/signing?theme=dark");
    expect(q(".vg-box-title").textContent).toBe("Signing");
    expect(document.querySelector("[data-vg]")!.getAttribute("data-vg-theme")).toBe("light");
    click(q(".vg-box [data-vg-close]"));
    expect(location.hash).toBe("");
  });
});

describe("tab URLs", () => {
  function atPath(path: string) {
    history.replaceState(null, "", path);
    document.head.innerHTML =
      '<title>Screenshots</title><meta name="description" content="All of them">' +
      '<link rel="canonical" href="https://example.com/screenshots/iphone">';
    document.body.innerHTML = `<main>${golden("tab-paths")}</main>`;
    return hydrate(document.querySelector("main")!);
  }
  const description = () => document.querySelector('meta[name="description"]')!.getAttribute("content");
  const canonical = () => document.querySelector('link[rel="canonical"]')!.getAttribute("href");
  afterEach(() => {
    history.replaceState(null, "", "/page");
    document.head.innerHTML = "";
    vi.restoreAllMocks();
  });

  it("switch in place on a click and move the URL, the title, the description and the canonical there", () => {
    // A second clear of any tab an earlier test chose.
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000_000);
    atPath("/screenshots/iphone");
    const start = history.length;
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    q("#vg-tab-web").dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(location.pathname).toBe("/screenshots/web");
    expect(location.hash).toBe("");
    expect(history.length).toBe(start + 1);
    expect(document.title).toBe("Fleetlayer on the web: screenshots");
    expect(description()).toBe("Every screen of Fleetlayer's web app.");
    expect(canonical()).toBe(`${location.origin}/screenshots/web`);
  });

  it("leave a click with a modifier key to the browser, which opens the tab's page", () => {
    atPath("/screenshots/iphone");
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, metaKey: true });
    q("#vg-tab-web").dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
    expect(q("#vg-panel-iphone").hidden).toBe(false);
  });

  it("follow back and forward, and keep the open screen in the hash", () => {
    atPath("/screenshots/iphone");
    click(q('#vg-panel-iphone [data-vg-screen="ios/approval"] a'));
    expect(location.pathname + location.hash).toBe("/screenshots/iphone#vg/ios/approval");
    click(q(".vg-box [data-vg-close]"));
    history.replaceState(null, "", "/screenshots/mac-approver");
    dispatchEvent(new PopStateEvent("popstate"));
    expect(q("#vg-panel-mac-approver").hidden).toBe(false);
    expect(document.title).toBe("Fleetlayer's Mac approver");
    // No description of its own: the page's stays (the iPhone page's own, never set here).
    expect(description()).toBe("All of them");
  });

  it("show the tab the path names when one page serves every path", () => {
    atPath("/screenshots/web/");
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(q("#vg-tab-web").getAttribute("aria-selected")).toBe("true");
    expect(document.title).toBe("Fleetlayer on the web: screenshots");
    expect(location.pathname).toBe("/screenshots/web/");
  });
});
