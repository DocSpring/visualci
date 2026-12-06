// The Screenshot component's markup is the contract's: for each case in contract/screenshots, rendering it with the
// case's options gives exactly its HTML. A screen with no shot for what's asked fails the render.
import { experimental_AstroContainer as AstroContainer } from "astro/container";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import Screenshot from "../src/Screenshot.astro";

const dir = join(import.meta.dirname, "../../contract/screenshots");
const manifest = readFileSync(join(dir, "manifest.json"), "utf8");
const fetch = async () => new Response(manifest);
const MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json";

describe("Screenshot", () => {
  for (const file of readdirSync(join(dir, "cases"))
    .filter((f) => f.endsWith(".json"))
    .sort()) {
    it(`renders the ${file} case's markup`, async () => {
      const container = await AstroContainer.create();
      const html = await container.renderToString(Screenshot, {
        props: { ...JSON.parse(readFileSync(join(dir, "cases", file), "utf8")), manifest: MANIFEST, fetch },
      });
      expect(html).toBe(readFileSync(join(dir, "cases", file.replace(/\.json$/, ".html")), "utf8"));
    });
  }

  it("fails when the screen has no shot for what's asked", async () => {
    const container = await AstroContainer.create();
    await expect(
      container.renderToString(Screenshot, { props: { screen: "billing", theme: "dark", manifest: MANIFEST, fetch } }),
    ).rejects.toThrow(
      `The screenshot can't show ${MANIFEST}: gallery screen billing in group Web has no dark desktop screenshot`,
    );
  });
});
