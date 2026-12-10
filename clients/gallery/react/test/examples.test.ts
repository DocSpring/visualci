// The code in the docs' guide (frontend/content/docs/gallery/react.md) comes from examples/next, and this builds that
// site with a real `next build`, offline: the manifest is the contract's fleetlayer fixture (its project is acme/web,
// the examples' placeholder), served by the stub fetch the library's example tests preload. Each prerendered page has
// the contract's markup for its options, the stylesheet, and the client chunk that hydrates it (a browser runs it in
// scripts/screenshots/gallery-frameworks.mjs). Run `pnpm build` first: the example imports the built packages.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { buildModel, render, screenshot, type Manifest, type Options } from "visualci-gallery/render";

const site = join(import.meta.dirname, "../examples/next");
const fixture = join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json");
const stub = join(import.meta.dirname, "../../js/test/stub-fetch.mjs");
const MANIFEST_URL = "https://app.visualci.com/g/acme/web/gallery.json";

function build(distDir: string, env: Record<string, string> = {}) {
  execFileSync(join(site, "node_modules/.bin/next"), ["build"], {
    cwd: site,
    stdio: "pipe",
    env: {
      ...process.env,
      NEXT_TELEMETRY_DISABLED: "1",
      NEXT_DIST_DIR: distDir,
      NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ""} --import ${stub}`.trim(),
      GALLERY_STUB_MANIFEST: fixture,
      ...env,
    },
  });
}

const dist = join(site, ".next");
const failed = join(site, ".next-failed");
beforeAll(() => build(".next"), 120_000);
afterAll(() => rmSync(failed, { recursive: true, force: true }));

const page = (name: string) => readFileSync(join(dist, "server/app", `${name}.html`), "utf8");
const markup = (options: Options) =>
  render(buildModel(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, options)).trim();

describe("examples/next", () => {
  it("app/screenshots/page.tsx: the server renders the gallery, with the stylesheet and the client chunk", () => {
    const html = page("screenshots");
    expect(html).toContain(
      markup({ screens: { overview: { title: "Overview", caption: "Everything at a glance." } }, order: ["overview"] }),
    );
    const css = /<link rel="stylesheet" href="(\/_next\/[^"]+\.css)"/.exec(html);
    expect(css, "the stylesheet").not.toBeNull();
    const cssText = readFileSync(join(dist, css![1].replace("/_next/", "")), "utf8");
    expect(cssText).toContain(".vg-grid");
    expect(cssText).toContain("--vg-accent:var(--color-brand)");
  });

  it("app/tour/page.tsx: the title, screens, order, groups and groupOrder", () => {
    expect(page("tour")).toContain(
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

  it("app/page.tsx: a strip for the homepage, with a link to every screenshot", () => {
    expect(page("index")).toContain(
      markup({ layout: "strip", title: null, credit: false, seeAll: { href: "/screenshots" } }),
    );
  });

  it("app/app/page.tsx: with themeSwitch={false} the gallery follows the site's toggle", () => {
    const html = page("app");
    expect(html).toContain(markup({ themeSwitch: false }));
    expect(html).toContain('id="theme-toggle"');
  });

  it("app/overview/page.tsx: one screenshot, a <picture> with the dark shot for dark readers", () => {
    const shot = screenshot(JSON.parse(readFileSync(fixture, "utf8")) as Manifest, { screen: "overview", link: true });
    expect(shot).toContain("<picture>");
    expect(page("overview")).toContain(`<span>${shot}</span>`);
  });

  it("app/shots/[[...group]]/page.tsx: a page per group, with its tab showing, its title, description and canonical URL", () => {
    const groups = {
      Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
      iPhone: { pageTitle: "Acme for iPhone: screenshots", description: "Acme's iPhone app, screen by screen." },
    };
    const cases: [string, string, string, string][] = [
      ["shots", "Web", "Acme on the web: screenshots", "/shots/web"],
      ["shots/web", "Web", "Acme on the web: screenshots", "/shots/web"],
      ["shots/iphone", "iPhone", "Acme for iPhone: screenshots", "/shots/iphone"],
    ];
    for (const [name, group, title, canonical] of cases) {
      const html = page(name);
      expect(html, name).toContain(markup({ tabPaths: "/shots", groups, group }));
      expect(html, name).toContain(`<title>${title}</title>`);
      expect(html, name).toContain(`<link rel="canonical" href="https://acme.example${canonical}"/>`);
    }
    expect(page("shots/iphone")).toContain(
      `<meta name="description" content="Acme&#x27;s iPhone app, screen by screen."/>`,
    );
  });

  it("fails the build, naming the manifest, when it can't be read", () => {
    let error: (Error & { stdout?: Buffer; stderr?: Buffer }) | undefined;
    try {
      build(".next-failed", { GALLERY_STUB_STATUS: "503" });
    } catch (e) {
      error = e as Error;
    }
    expect(error).toBeDefined();
    expect(`${error!.stdout}${error!.stderr}`).toContain(
      `The screenshots gallery couldn't read ${MANIFEST_URL}: HTTP 503`,
    );
    expect(existsSync(join(failed, "server/app/screenshots.html"))).toBe(false);
  }, 180_000);
});
