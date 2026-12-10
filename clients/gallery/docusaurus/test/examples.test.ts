// The code in the docs' guide (frontend/content/docs/gallery/docusaurus.md) comes from examples/site, and this builds
// that site with a real `docusaurus build`, offline: the manifest is the contract's fleetlayer fixture (its project is
// acme/web, the examples' placeholder), served by the stub fetch the library's example tests preload. Each page has
// the contract's markup for its options and the stylesheet; a browser runs the hydrating script in
// scripts/screenshots/gallery-frameworks.mjs. Run `pnpm build` first: the example imports the built packages.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { buildModel, render, screenshot, type Manifest, type Options } from "visualci-gallery/render";

const site = join(import.meta.dirname, "../examples/site");
const fixture = join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json");
const stub = join(import.meta.dirname, "../../js/test/stub-fetch.mjs");
const MANIFEST_URL = "https://app.visualci.com/g/acme/web/gallery.json";

function build(outDir: string, env: Record<string, string> = {}) {
  execFileSync(join(site, "node_modules/.bin/docusaurus"), ["build", "--out-dir", outDir], {
    cwd: site,
    stdio: "pipe",
    env: {
      ...process.env,
      DOCUSAURUS_TELEMETRY_DISABLED: "1",
      NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ""} --import ${stub}`.trim(),
      GALLERY_STUB_MANIFEST: fixture,
      ...env,
    },
  });
}

const dist = join(site, "build");
const failed = join(site, "build-failed");
beforeAll(() => build("build"), 180_000);
afterAll(() => rmSync(failed, { recursive: true, force: true }));

const page = (path: string) => readFileSync(join(dist, path, "index.html"), "utf8");
/** The contract's markup for these options: the component hands it to React as raw HTML, so it appears as it is. */
const markup = (options: Options) =>
  render(buildModel(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, options)).trim();

describe("examples/site", () => {
  it("docusaurus.config.js pages: a page per group, each with its title, description and canonical URL", () => {
    const head = (path: string) => {
      const html = page(path);
      return {
        title: /<title[^>]*>([^<]*)<\/title>/.exec(html)?.[1],
        description: /<meta[^>]*name="description"[^>]*content="([^"]*)"/.exec(html)?.[1] ?? null,
        canonical: [...html.matchAll(/<link[^>]*rel="canonical"[^>]*href="([^"]*)"/g)].map((m) => m[1]),
      };
    };
    expect(head("shots/iphone")).toEqual({
      title: "Acme for iPhone: screenshots",
      description: "Acme&#x27;s iPhone app, screen by screen.",
      canonical: ["https://acme.example/shots/iphone"],
    });
    // The bare path shows the first group, its canonical URL the first group's page.
    expect(head("shots")).toEqual({ ...head("shots/web"), canonical: ["https://acme.example/shots/web"] });
    const options = {
      groups: {
        Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
        iPhone: { pageTitle: "Acme for iPhone: screenshots", description: "Acme's iPhone app, screen by screen." },
      },
      tabPaths: "/shots",
    };
    expect(page("shots/iphone")).toContain(markup({ ...options, group: "iPhone" }));
    expect(page("shots")).toContain(markup({ ...options, group: "Web" }));
  });

  it("docs/screenshots.mdx: the gallery is in the page's HTML, with the stylesheet", () => {
    expect(page("docs/screenshots")).toContain(
      markup({
        title: null,
        screens: { overview: { title: "Overview", caption: "Everything at a glance." } },
        order: ["overview"],
      }),
    );
    const css = readdirSync(join(dist, "assets/css"))
      .map((f) => readFileSync(join(dist, "assets/css", f), "utf8"))
      .join("");
    expect(css).toContain(".vg-grid");
    expect(css).toContain("--vg-accent:var(--ifm-color-primary)");
  });

  it("docs/tour.mdx: the title, screens, order, groups and groupOrder", () => {
    expect(page("docs/tour")).toContain(
      markup({
        title: "See it in action",
        headingLevel: 2,
        screens: {
          overview: { title: "Overview", caption: "What needs you, at a glance." },
          "ios/sessions": { title: "Sessions", caption: "Every session on every machine." },
        },
        order: ["overview", "access"],
        groups: { "Mac approver": { title: "On the Mac", fit: "contain" } },
        groupOrder: ["iPhone", "Web"],
      }),
    );
  });

  it("src/pages/index.tsx: a strip for the homepage, with a link to every screenshot", () => {
    expect(page("")).toContain(
      markup({ layout: "strip", title: null, credit: false, seeAll: { href: "/docs/screenshots" } }),
    );
  });

  it("docs/overview.mdx: one screenshot, a <picture> with the dark shot for dark readers", () => {
    const shot = screenshot(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, { screen: "overview", link: true });
    expect(shot).toContain("<picture>");
    expect(page("docs/overview")).toContain(`<span>${shot}</span>`);
  });

  it("docs/app.mdx: with themeSwitch={false} the gallery follows Docusaurus's toggle", () => {
    expect(page("docs/app")).toContain(markup({ title: null, themeSwitch: false }));
  });

  it("fails the build, naming the manifest, when it can't be read", () => {
    let error: (Error & { stdout?: Buffer; stderr?: Buffer }) | undefined;
    try {
      build("build-failed", { GALLERY_STUB_STATUS: "503" });
    } catch (e) {
      error = e as Error;
    }
    expect(error).toBeDefined();
    expect(`${error!.stdout}${error!.stderr}`).toContain(
      `The screenshots gallery couldn't read ${MANIFEST_URL}: HTTP 503`,
    );
    expect(existsSync(join(failed, "docs/screenshots/index.html"))).toBe(false);
  }, 180_000);
});
