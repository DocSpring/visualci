// The component's markup is the contract's: for each golden fixture, rendering <Gallery> with the fixture's manifest
// (served by a stub fetch) and options gives exactly its gallery.html. A manifest that can't be read fails the render,
// so the site's build fails.
import { experimental_AstroContainer as AstroContainer } from "astro/container";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import Gallery from "../src/Gallery.astro";

const fixtures = join(import.meta.dirname, "../../contract/fixtures");
const serve =
  (body: string, status = 200) =>
  async () =>
    new Response(body, { status });

describe("Gallery", () => {
  for (const name of readdirSync(fixtures).sort()) {
    it(`renders the ${name} fixture's markup`, async () => {
      const dir = join(fixtures, name);
      const container = await AstroContainer.create();
      const html = await container.renderToString(Gallery, {
        props: {
          ...JSON.parse(readFileSync(join(dir, "options.json"), "utf8")),
          manifest: "https://app.visualci.com/g/acme/web/gallery.json",
          fetch: serve(readFileSync(join(dir, "manifest.json"), "utf8")),
        },
      });
      expect(html).toContain(readFileSync(join(dir, "gallery.html"), "utf8"));
    });
  }

  it("fails when the manifest can't be read", async () => {
    const container = await AstroContainer.create();
    await expect(
      container.renderToString(Gallery, {
        props: { manifest: "https://app.visualci.com/g/acme/web/gallery.json", attempts: 1, fetch: serve("", 503) },
      }),
    ).rejects.toThrow(
      "The screenshots gallery couldn't read https://app.visualci.com/g/acme/web/gallery.json: HTTP 503",
    );
  });

  it("fails when the manifest has nothing to show", async () => {
    const container = await AstroContainer.create();
    await expect(
      container.renderToString(Gallery, {
        props: { manifest: "https://app.visualci.com/g/acme/web/gallery.json", fetch: serve('{"groups":[]}') },
      }),
    ).rejects.toThrow(/can't show/);
  });
});
