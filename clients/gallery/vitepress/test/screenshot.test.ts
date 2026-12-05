// The Screenshot component's markup is the contract's: for each case in contract/screenshots, Vue's server renderer
// gives exactly its HTML inside one <span>.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { createSSRApp, h } from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it } from "vitest";
import Screenshot from "../src/Screenshot.js";

const dir = join(import.meta.dirname, "../../contract/screenshots");
const manifest = "https://app.visualci.com/g/acme/screenshots.json";
const app = (props: Record<string, unknown>) => createSSRApp({ render: () => h(Screenshot, props as never) });

describe("Screenshot", () => {
  for (const file of readdirSync(join(dir, "cases"))
    .filter((f) => f.endsWith(".json"))
    .sort()) {
    it(`renders the ${file} case's markup`, async () => {
      const options = JSON.parse(readFileSync(join(dir, "cases", file), "utf8"));
      const html = readFileSync(join(dir, "cases", file.replace(/\.json$/, ".html")), "utf8");
      expect(await renderToString(app({ manifest, ...options }))).toBe(`<span>${html}</span>`);
    });
  }

  it("fails when the screen has no shot for what's asked", async () => {
    await expect(renderToString(app({ manifest, screen: "billing", theme: "dark" }))).rejects.toThrow(
      `The screenshot can't show ${manifest}: gallery screen billing in group Web has no dark desktop screenshot`,
    );
  });
});
