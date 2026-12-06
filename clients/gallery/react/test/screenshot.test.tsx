// The Screenshot component's markup is the contract's: for each case in contract/screenshots, exactly its HTML inside
// one <span>. A manifest that can't be read, or a screen with no shot for what's asked, throws.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Screenshot } from "../src/index.js";

const dir = join(import.meta.dirname, "../../contract/screenshots");
const manifest = readFileSync(join(dir, "manifest.json"), "utf8");
const serve =
  (body: string, status = 200) =>
  async () =>
    new Response(body, { status });
const MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json";

describe("Screenshot", () => {
  const cases = readdirSync(join(dir, "cases"))
    .filter((f) => f.endsWith(".json"))
    .sort();
  for (const file of cases) {
    it(`renders the ${file} case's markup`, async () => {
      const options = JSON.parse(readFileSync(join(dir, "cases", file), "utf8"));
      const html = renderToString(await Screenshot({ ...options, manifest: MANIFEST, fetch: serve(manifest) }));
      expect(html).toBe(`<span>${readFileSync(join(dir, "cases", file.replace(/\.json$/, ".html")), "utf8")}</span>`);
    });
  }

  it("takes a class for its span", async () => {
    const html = renderToString(
      await Screenshot({ screen: "billing", className: "hero", manifest: MANIFEST, fetch: serve(manifest) }),
    );
    expect(html).toMatch(/^<span class="hero"><img /);
  });

  it("fails when the manifest can't be read", async () => {
    await expect(
      Screenshot({ screen: "overview", manifest: MANIFEST, attempts: 1, fetch: serve("", 503) }),
    ).rejects.toThrow(`The screenshots gallery couldn't read ${MANIFEST}: HTTP 503`);
  });

  it("fails when the screen has no shot for what's asked", async () => {
    await expect(
      Screenshot({ screen: "billing", theme: "dark", manifest: MANIFEST, fetch: serve(manifest) }),
    ).rejects.toThrow(
      `The screenshot can't show ${MANIFEST}: gallery screen billing in group Web has no dark desktop screenshot`,
    );
  });
});
