// dist/gallery.iife.js, the ES5 file for sites without a bundler: it sets window.VisualCIGallery and hydrates the
// contract's markup. Run `pnpm build` first (CI does).
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { JSDOM } from "jsdom";
import { expect, it } from "vitest";

const file = join(import.meta.dirname, "../dist/gallery.iife.js");

it("dist/gallery.iife.js hydrates the golden markup with nothing but window.VisualCIGallery", () => {
  expect(existsSync(file), "dist/gallery.iife.js is missing: run pnpm build before the tests").toBe(true);
  const html = readFileSync(join(import.meta.dirname, "../../contract/fixtures/fleetlayer/gallery.html"), "utf8");
  const dom = new JSDOM(`<main>${html}</main>`, { runScripts: "outside-only" });
  const before = new Set(Object.keys(dom.window));
  Object.assign(dom.window, {
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  });
  dom.window.eval(readFileSync(file, "utf8"));
  const added = Object.keys(dom.window).filter((k) => !before.has(k) && k !== "matchMedia");
  expect(added).toEqual(["VisualCIGallery"]);
  const g = dom.window.VisualCIGallery.hydrate(dom.window.document.querySelector("main"));
  expect(g.root.dataset.vgTheme).toBe("light");
  expect(g.root.dataset.vgSize).toBe("desktop");
});
