// A real `astro build` of a site using the component (test/site): the page has the contract's markup, the default
// stylesheet and the script that hydrates it, as files (no inline script, for sites with a strict CSP).
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

const site = join(import.meta.dirname, "site");
const fixture = join(import.meta.dirname, "../../contract/fixtures/fleetlayer");

it("builds a page with the markup, the stylesheet and the hydrating script", () => {
  // The CLI in its own process: Astro's build doesn't run inside Vitest's Vite.
  execFileSync(join(import.meta.dirname, "../node_modules/.bin/astro"), ["build", "--root", site], {
    stdio: "pipe",
    env: {
      ...process.env,
      GALLERY_MANIFEST: join(fixture, "manifest.json"),
      GALLERY_OPTIONS: join(fixture, "options.json"),
    },
  });
  const dist = join(site, "dist");
  const page = readFileSync(join(dist, "index.html"), "utf8");
  const golden = readFileSync(join(fixture, "gallery.html"), "utf8");
  expect(page).toContain(golden.trim());
  const assets = readdirSync(join(dist, "_astro"));
  const css = assets
    .filter((f) => f.endsWith(".css"))
    .map((f) => readFileSync(join(dist, "_astro", f), "utf8"))
    .join("");
  expect(css).toContain(".vg-grid");
  expect(page).toMatch(/<link rel="stylesheet" href="\/_astro\/[^"]+\.css"/);
  const script = /<script type="module" src="(\/_astro\/[^"]+\.js)"><\/script>/.exec(page);
  expect(script, "the hydrating script, as a file").not.toBeNull();
  expect(readFileSync(join(dist, script![1]), "utf8")).toContain("data-vg");
  expect(page).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/);
}, 60_000);
