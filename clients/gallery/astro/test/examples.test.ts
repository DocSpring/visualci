// @vitest-environment jsdom
// The code in the docs' guide (frontend/content/docs/gallery/astro.md) comes from examples/site, and this builds that
// site with a real `astro build`, offline: the manifest is the contract's fleetlayer fixture (its project is acme/web,
// the examples' placeholder), served by the stub fetch the library's example tests preload. Then each built page's
// own script hydrates its gallery. Run `pnpm build` first: the component imports the built library.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { buildModel, render, screenshot, type Manifest } from "@visualci-com/gallery/render";

const site = join(import.meta.dirname, "../examples/site");
const fixture = join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json");
const stub = join(import.meta.dirname, "../../js/test/stub-fetch.mjs");
const MANIFEST_URL = "https://app.visualci.com/g/acme/web/gallery.json";

/** `astro build` of the example site, in its own process (Astro's build doesn't run inside Vitest's Vite), with every
 * fetch of the manifest stubbed. The output stays inside the site: Astro moves files into it with rename(). */
function build(outDir: string, env: Record<string, string> = {}) {
  execFileSync(join(import.meta.dirname, "../node_modules/.bin/astro"), ["build", "--outDir", outDir], {
    cwd: site,
    stdio: "pipe",
    env: {
      ...process.env,
      ASTRO_TELEMETRY_DISABLED: "1",
      NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ""} --import ${stub}`.trim(),
      GALLERY_STUB_MANIFEST: fixture,
      ...env,
    },
  });
}

const dist = join(site, "dist");
const failed = join(site, "dist-failed");
beforeAll(() => build(dist), 60_000);
afterAll(() => {
  rmSync(dist, { recursive: true, force: true });
  rmSync(failed, { recursive: true, force: true });
});

let runs = 0;
const page = (path: string) => readFileSync(join(dist, path, "index.html"), "utf8");
const q = <T extends Element = HTMLElement>(s: string) => document.querySelector<T>(s)!;
const qa = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];
const click = (el: Element) =>
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));

/** Puts a built page in the document and runs its scripts as a browser would: the module files, then inline ones. */
async function open(path: string) {
  const html = page(path);
  const doc = new DOMParser().parseFromString(html, "text/html");
  for (const { name, value } of doc.documentElement.attributes) document.documentElement.setAttribute(name, value);
  document.body.innerHTML = doc.body.innerHTML;
  for (const s of doc.querySelectorAll("script")) {
    const src = s.getAttribute("src");
    if (src) await import(/* @vite-ignore */ `${join(dist, src)}?run=${++runs}`);
    else new Function(s.textContent!)();
  }
}

// jsdom has no matchMedia.
Object.assign(globalThis, {
  matchMedia: (q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} }),
});
afterEach(() => {
  // What Astro's view transitions send before a new page: the component's script lets the old galleries go.
  document.dispatchEvent(new Event("astro:before-swap"));
  document.documentElement.removeAttribute("data-theme");
  document.body.innerHTML = "";
});

describe("examples/site", () => {
  it("screenshots.astro: the smallest page renders the gallery, with the stylesheet and the script that hydrates it", async () => {
    const html = page("screenshots");
    const model = buildModel(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, {
      screens: { overview: { title: "Overview", caption: "Everything at a glance." } },
      order: ["overview"],
    });
    expect(html).toContain(render(model).trim());
    const css = readdirSync(join(dist, "_astro")).filter((f) => f.endsWith(".css"));
    expect(css.map((f) => readFileSync(join(dist, "_astro", f), "utf8")).join("")).toContain(".vg-grid");
    expect(html).toMatch(/<link rel="stylesheet" href="\/_astro\/[^"]+\.css"/);

    await open("screenshots");
    expect(q("section.vg").dataset.vgTheme).toBe("light");
    q("#vg-panel-web [data-vg-dim=theme] [data-vg-set=dark]").click();
    expect(q("section.vg").dataset.vgTheme).toBe("dark");
  });

  it("tour.astro: the title, screens, order, groups and groupOrder", async () => {
    await open("tour");
    expect(q("h2.vg-title").textContent).toBe("See it in action");
    expect(qa('[role="tab"]').map((t) => t.textContent)).toEqual(["iPhone", "Web", "Mac approver"]);
    expect(
      qa("#vg-panel-web .vg-card")
        .slice(0, 2)
        .map((c) => c.dataset.vgScreen),
    ).toEqual(["overview", "access"]);
    expect(q('[data-vg-screen="ios/sessions"] .vg-caption').textContent).toBe("Every session on every machine.");
    expect(q("#vg-panel-mac-approver .vg-group-title").textContent).toBe("On the Mac");
    expect(qa("#vg-panel-mac-approver .vg-card").every((c) => c.dataset.vgFit === "contain")).toBe(true);
  });

  it("index.astro: a strip for the homepage, with a link to every screenshot", async () => {
    await open("");
    const root = q("section.vg");
    expect(root.dataset.vgLayout).toBe("strip");
    expect(root.querySelector(".vg-title, .vg-credit")).toBeNull();
    expect(
      qa(".vg-track .vg-card")
        .slice(0, 2)
        .map((c) => c.dataset.vgScreen),
    ).toEqual(["overview", "access"]);
    const seeAll = q<HTMLAnchorElement>(".vg-see-all a");
    expect([seeAll.getAttribute("href"), seeAll.textContent]).toEqual(["/screenshots/", "See all screenshots"]);
    expect(root.dataset.vgTheme).toBe("light");
  });

  it("overview.astro: one screenshot, a <picture> with the dark shot for dark readers", () => {
    const shot = screenshot(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, { screen: "overview", link: true });
    expect(shot).toContain("<picture>");
    expect(page("overview")).toContain(shot.trim());
  });

  it("app.astro: with themeSwitch={false} the gallery follows the layout's toggle", async () => {
    await open("app");
    const root = q("section.vg");
    expect(root.dataset.vgThemeSource).toBe("page");
    expect(qa("[data-vg-dim=theme]")).toEqual([]);
    expect(root.dataset.vgTheme).toBe("light");
    q("#theme-toggle").click();
    await vi.waitFor(() => expect(root.dataset.vgTheme).toBe("dark"));
  });

  it("site.css: the layout's stylesheet sets the --vg-* variables", () => {
    const html = page("app");
    expect(html).toContain(".vg{--vg-ink:var(--color-text)");
    expect(html).toContain("--vg-accent:var(--color-brand)");
  });

  it("shots/[...group].astro: a page per group, each with its title, description and canonical URL", async () => {
    const head = (path: string) => {
      const doc = new DOMParser().parseFromString(page(path), "text/html");
      return {
        title: doc.title,
        description: doc.querySelector('meta[name="description"]')?.getAttribute("content") ?? null,
        canonical: doc.querySelector('link[rel="canonical"]')!.getAttribute("href"),
        shown: doc.querySelector('[role="tab"][aria-selected="true"]')!.getAttribute("href"),
      };
    };
    expect(head("shots/iphone")).toEqual({
      title: "Acme for iPhone: screenshots",
      description: "Acme's iPhone app, screen by screen.",
      canonical: "https://example.com/shots/iphone",
      shown: "/shots/iphone",
    });
    // The bare path shows the first group, its canonical URL the first group's page.
    expect(head("shots")).toEqual({ ...head("shots/web"), canonical: "https://example.com/shots/web" });
    expect(head("shots/mac-approver")).toMatchObject({ title: "The Mac approver", description: null });

    history.replaceState(null, "", "/shots/iphone");
    await open("shots/iphone");
    click(q('[role="tab"][href="/shots/web"]'));
    expect(q("#vg-panel-web").hidden).toBe(false);
    expect(location.pathname).toBe("/shots/web");
    history.replaceState(null, "", "/");
  });

  it("fails the build, naming the manifest, when it can't be read", () => {
    let error: (Error & { stdout?: Buffer; stderr?: Buffer }) | undefined;
    try {
      build(failed, { GALLERY_STUB_STATUS: "503" });
    } catch (e) {
      error = e as Error;
    }
    expect(error).toBeDefined();
    expect(`${error!.stdout}${error!.stderr}`).toContain(
      `The screenshots gallery couldn't read ${MANIFEST_URL}: HTTP 503`,
    );
    expect(existsSync(join(failed, "screenshots/index.html"))).toBe(false);
  }, 60_000);
});
