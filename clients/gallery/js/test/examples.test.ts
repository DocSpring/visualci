// @vitest-environment jsdom
// The code in the docs' guide (frontend/content/docs/gallery/js.md) comes from examples/, and these tests run each
// example the way a site would, offline: the manifest is the contract's fleetlayer fixture (its project is acme/web,
// the examples' placeholder), served by a stub fetch. Run `pnpm build` first: the examples use the built package.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as jsdom from "jsdom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { buildModel, render, type Manifest } from "../src/index.js";

const examples = join(import.meta.dirname, "../examples");
const dist = join(import.meta.dirname, "../dist");
/** The example page loads this package's own version from jsDelivr: bump the page with the package. */
const CDN = `https://cdn.jsdelivr.net/npm/@visualci-com/gallery@${JSON.parse(readFileSync(join(import.meta.dirname, "../package.json"), "utf8")).version}/dist/`;
const fixture = join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json");
const manifestJson = readFileSync(fixture, "utf8");
const MANIFEST_URL = "https://app.visualci.com/g/acme/web/gallery.json";
const { JSDOM, VirtualConsole } = jsdom;
// jsdom 27's ResourceLoader: @types/jsdom 30 describes jsdom 28's interceptors in its place.
const { ResourceLoader } = jsdom as unknown as {
  ResourceLoader: new () => { fetch(url: string, options: object): Promise<Buffer> | null };
};

/** A fetch that serves the fixture at the examples' manifest URL, or answers `status`. */
function stubFetch(status = 200) {
  return vi.fn(async (url: string | URL | Request) => {
    expect(String(url)).toBe(MANIFEST_URL);
    return status === 200 ? new Response(manifestJson) : new Response("unavailable", { status });
  });
}
const noMedia = (q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} });
// jsdom has no matchMedia. Set for the whole file: a gallery that follows <html data-theme> keeps watching it after
// its test.
Object.assign(globalThis, { matchMedia: noMedia });

let runs = 0;
/** An example module, run fresh (each one mounts when it's imported). The path is computed so the type check, which
 * runs before the build, doesn't follow it to `@visualci-com/gallery`'s built types. */
const run = (file: string) => import(/* @vite-ignore */ `${join(examples, file)}?run=${++runs}`);

/** The <body> of an example page. */
const body = (file: string) => /<body>([\s\S]*)<\/body>/.exec(readFileSync(join(examples, file), "utf8"))![1];

const q = <T extends Element = HTMLElement>(s: string) => document.querySelector<T>(s)!;
const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];
const hydrated = () => vi.waitFor(() => expect(q("section.vg")?.dataset.vgTheme).toBeTruthy());

it("the examples use the built package: run pnpm build first", () => {
  expect(existsSync(join(dist, "index.js"))).toBe(true);
});

describe("cdn/index.html: a script tag and mount(), no build step", () => {
  // The page's two jsDelivr URLs are served from dist/, as the published package would serve them.
  class Cdn extends ResourceLoader {
    fetch(url: string) {
      const file = url.startsWith(CDN) ? url.slice(CDN.length) : "";
      return /^[\w.-]+$/.test(file) ? Promise.resolve(readFileSync(join(dist, file))) : null;
    }
  }
  function open(fetch: ReturnType<typeof stubFetch>) {
    const errors: unknown[] = [];
    const virtualConsole = new VirtualConsole();
    virtualConsole.on("jsdomError", (e) => errors.push(e));
    const dom = new JSDOM(readFileSync(join(examples, "cdn/index.html"), "utf8"), {
      url: "https://acme.example/screenshots/",
      runScripts: "dangerously",
      resources: new Cdn() as unknown as "usable",
      virtualConsole,
      beforeParse(window) {
        Object.assign(window, { fetch, matchMedia: noMedia });
      },
    });
    return { dom, errors, doc: dom.window.document };
  }

  it("renders and hydrates the gallery from the manifest", async () => {
    const fetch = stubFetch();
    const { doc, errors } = open(fetch);
    await vi.waitFor(() =>
      expect(doc.querySelector<HTMLElement>("#screenshots > section.vg")?.dataset.vgTheme).toBe("light"),
    );
    expect(errors).toEqual([]);
    expect(fetch).toHaveBeenCalledOnce();
    const cards = [...doc.querySelectorAll<HTMLElement>("#vg-panel-web .vg-card")].map((c) => c.dataset.vgScreen);
    expect(cards[0]).toBe("overview");
    expect(doc.querySelector('[data-vg-screen="overview"] .vg-card-title')!.textContent).toBe("Overview");
    expect(doc.querySelector('[data-vg-screen="overview"] .vg-caption')!.textContent).toBe("Everything at a glance.");
    // The page's stylesheet is the published one.
    expect(doc.querySelector('link[rel="stylesheet"]')!.getAttribute("href")).toBe(`${CDN}gallery.css`);
    expect(existsSync(join(dist, "gallery.css"))).toBe(true);
    // Hydrated: the theme buttons work.
    doc.querySelector<HTMLElement>("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]")!.click();
    expect(doc.querySelector<HTMLElement>("section.vg")!.dataset.vgTheme).toBe("dark");
  });

  it("mount() from the script says so in the element and rejects when the manifest can't be read", async () => {
    const { dom, doc } = open(stubFetch());
    await vi.waitFor(() => expect(doc.querySelector("section.vg")).not.toBeNull());
    const el = doc.getElementById("screenshots")!;
    const failing = dom.window.VisualCIGallery.mount(el, {
      manifest: MANIFEST_URL,
      attempts: 1,
      fetch: stubFetch(503),
    });
    await expect(failing).rejects.toThrow(`The screenshots gallery couldn't read ${MANIFEST_URL}: HTTP 503`);
    expect(el.innerHTML).toBe('<p class="vg-error">The screenshots couldn\'t be loaded.</p>');
  });
});

describe("bundler: npm, import and mount()", () => {
  let fetch: ReturnType<typeof stubFetch>;
  beforeEach(() => {
    fetch = stubFetch();
    vi.stubGlobal("fetch", fetch);
    document.documentElement.removeAttribute("data-theme");
  });
  afterEach(() => {
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
  });

  it("main.ts renders the page in index.html and hydrates it", async () => {
    document.body.innerHTML = body("bundler/index.html");
    await run("bundler/main.ts");
    await hydrated();
    expect(fetch).toHaveBeenCalledOnce();
    expect(q("#screenshots > section.vg").dataset.vgTheme).toBe("light");
    // The model from the same manifest and options decides the cards.
    const model = buildModel(JSON.parse(manifestJson) as Manifest, {
      screens: { overview: { title: "Overview", caption: "Everything at a glance." } },
      order: ["overview"],
    });
    expect(qa("#vg-panel-web .vg-card").map((c) => c.dataset.vgScreen)).toEqual(
      model.groups[0].screens.map((s) => s.key),
    );
    expect(q('[data-vg-screen="overview"] .vg-caption').textContent).toBe("Everything at a glance.");
    q("#vg-panel-web [data-vg-dim=size] [data-vg-set=phone]").click();
    expect(q("section.vg").dataset.vgSize).toBe("phone");
  });

  it("options.ts: the title, screens, order, groups and groupOrder", async () => {
    document.body.innerHTML = '<div id="screenshots"></div>';
    await run("bundler/options.ts");
    await hydrated();
    expect(q("h2.vg-title").textContent).toBe("See it in action");
    expect(qa('[role="tab"]').map((t) => t.textContent)).toEqual(["iPhone", "Web", "Mac approver"]);
    expect(
      qa("#vg-panel-web .vg-card")
        .slice(0, 2)
        .map((c) => c.dataset.vgScreen),
    ).toEqual(["overview", "access"]);
    expect(q('[data-vg-screen="ios/sessions"] .vg-card-title').textContent).toBe("Sessions");
    expect(q("#vg-panel-mac-approver .vg-group-title").textContent).toBe("On the Mac");
    expect(qa("#vg-panel-mac-approver .vg-card").every((c) => c.dataset.vgFit === "contain")).toBe(true);
  });

  it("follow-page.ts: without theme buttons the gallery follows <html data-theme>", async () => {
    document.body.innerHTML = body("bundler/follow-page.html");
    await run("bundler/follow-page.ts");
    await hydrated();
    expect(q("section.vg").dataset.vgThemeSource).toBe("page");
    expect(qa("[data-vg-dim=theme]")).toEqual([]);
    expect(q("section.vg").dataset.vgTheme).toBe("light");
    q("#theme-toggle").click();
    await vi.waitFor(() => expect(q("section.vg").dataset.vgTheme).toBe("dark"));
    q("#theme-toggle").click();
    await vi.waitFor(() => expect(q("section.vg").dataset.vgTheme).toBe("light"));
  });

  it("strip.ts: one row for a homepage, with a link to every screenshot", async () => {
    document.body.innerHTML = '<div id="home-screenshots"></div>';
    await run("bundler/strip.ts");
    await hydrated();
    const root = q("#home-screenshots > section.vg");
    expect(root.dataset.vgLayout).toBe("strip");
    expect(root.querySelector(".vg-title")).toBeNull();
    expect(root.querySelector(".vg-credit")).toBeNull();
    expect(
      qa(".vg-track .vg-card")
        .slice(0, 2)
        .map((c) => c.dataset.vgScreen),
    ).toEqual(["overview", "access"]);
    const seeAll = q<HTMLAnchorElement>(".vg-see-all a");
    expect([seeAll.getAttribute("href"), seeAll.textContent]).toEqual(["/screenshots/", "See all screenshots"]);
  });

  it("mount() says so in the element and rejects when the manifest can't be read", async () => {
    document.body.innerHTML = body("bundler/index.html");
    const { mount } = await import(/* @vite-ignore */ join(dist, "index.js"));
    const el = q("#screenshots");
    await expect(mount(el, { manifest: MANIFEST_URL, attempts: 1, fetch: stubFetch(404) })).rejects.toThrow(
      `couldn't read ${MANIFEST_URL}: HTTP 404`,
    );
    expect(el.textContent).toBe("The screenshots couldn't be loaded.");
  });
});

describe("prerender: render() when the site builds, hydrate() in the browser", () => {
  const stub = join(import.meta.dirname, "stub-fetch.mjs");
  const pkg = join(import.meta.dirname, "..");
  let site: string;
  beforeEach(() => {
    // A site's folder with the example's files, and the two packages it installs from npm: this package and esbuild.
    site = mkdtempSync(join(tmpdir(), "vg-prerender-"));
    for (const file of ["build.mjs", "client.ts", "src"])
      cpSync(join(examples, "prerender", file), join(site, file), { recursive: true });
    mkdirSync(join(site, "node_modules/@visualci-com"), { recursive: true });
    symlinkSync(pkg, join(site, "node_modules/@visualci-com/gallery"), "dir");
    symlinkSync(realpathSync(join(pkg, "node_modules/esbuild")), join(site, "node_modules/esbuild"), "dir");
  });
  afterEach(() => {
    rmSync(site, { recursive: true, force: true });
  });
  const build = (env: Record<string, string> = {}) =>
    execFileSync(process.execPath, ["--import", stub, join(site, "build.mjs")], {
      cwd: site,
      stdio: "pipe",
      env: { ...process.env, GALLERY_STUB_MANIFEST: fixture, ...env },
    });

  it("build.mjs writes the gallery into the page and bundles client.ts, which hydrates it", async () => {
    build();
    const page = readFileSync(join(site, "dist/screenshots.html"), "utf8");
    // The page with render() of the same manifest and options in place of the placeholder.
    const options = {
      screens: { overview: { title: "Overview", caption: "Everything at a glance." } },
      order: ["overview"],
    };
    const template = readFileSync(join(examples, "prerender/src/screenshots.html"), "utf8");
    expect(page).toBe(
      template.replace("<!-- gallery -->", render(buildModel(JSON.parse(manifestJson) as Manifest, options))),
    );
    // The files the page links, served from dist/: the bundle of client.ts, and the gallery's stylesheet it imports.
    const dom = new JSDOM(page, { url: "https://acme.example/screenshots.html", runScripts: "outside-only" });
    const doc = dom.window.document;
    const served = (url: string) =>
      readFileSync(join(site, "dist", new URL(url, dom.window.location.href).pathname), "utf8");
    expect(served(doc.querySelector('link[rel="stylesheet"]')!.getAttribute("href")!)).toContain(".vg-card");
    const script = doc.querySelector<HTMLScriptElement>('script[type="module"]')!;
    expect(doc.querySelector('[data-vg-screen="overview"] .vg-caption')!.textContent).toBe("Everything at a glance.");
    expect(doc.querySelector<HTMLElement>("section.vg")!.dataset.vgTheme).toBeUndefined();
    // jsdom doesn't run module scripts; the bundle has no imports or exports left, so it runs as a classic one.
    Object.assign(dom.window, { matchMedia: noMedia });
    dom.window.eval(served(script.getAttribute("src")!));
    const root = doc.querySelector<HTMLElement>("section.vg")!;
    expect(root.dataset.vgTheme).toBe("light");
    doc.querySelector<HTMLElement>("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]")!.click();
    expect(root.dataset.vgTheme).toBe("dark");
  }, 30_000);

  it("build.mjs fails, naming the manifest, when it can't be read", () => {
    let error: (Error & { status?: number; stderr?: Buffer }) | undefined;
    try {
      build({ GALLERY_STUB_STATUS: "503" });
    } catch (e) {
      error = e as Error;
    }
    expect(error?.status).toBe(1);
    expect(String(error?.stderr)).toContain(`The screenshots gallery couldn't read ${MANIFEST_URL}: HTTP 503`);
    expect(existsSync(join(site, "dist"))).toBe(false);
  }, 15_000);
});

describe("theme/site.css", () => {
  it("sets only variables the default stylesheet has", () => {
    const defaults = new Set(
      readFileSync(join(import.meta.dirname, "../src/gallery.css"), "utf8").match(/--vg-[\w-]+(?=:)/g),
    );
    const set = readFileSync(join(examples, "theme/site.css"), "utf8").match(/--vg-[\w-]+(?=:)/g)!;
    expect(set.length).toBeGreaterThan(5);
    expect(set.filter((v) => !defaults.has(v))).toEqual([]);
  });

  // jsdom resolves the declarations that match an element, by source order alone: it has no specificity and no
  // inheritance of custom properties. So this checks only that gallery.css, loaded after site.css, declares nothing
  // on .vg that replaces the site's values. That the site's values win over the defaults on :where(:root), and reach
  // the gallery from an element around it, is checked in Chromium by scripts/screenshots/gallery.mjs.
  it("keeps the site's values on .vg with gallery.css loaded after it", () => {
    const css = (file: string) => readFileSync(file, "utf8");
    const dom = new JSDOM(
      `<style>${css(join(examples, "theme/site.css"))}</style><style>${css(join(dist, "gallery.css"))}</style>` +
        '<section class="vg"></section>',
    );
    const style = dom.window.getComputedStyle(dom.window.document.querySelector(".vg")!);
    expect(style.getPropertyValue("--vg-accent")).toBe("var(--color-brand)");
    expect(style.getPropertyValue("--vg-radius-md")).toBe("var(--radius)");
  });
});
