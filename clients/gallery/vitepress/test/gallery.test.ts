// @vitest-environment jsdom
// The component's markup is the contract's: for each golden fixture, Vue's server renderer gives exactly its
// gallery.html, inside one <div class="vp-raw"> (VitePress's router leaves links in it alone), with the options as
// attributes in either spelling. Vue hydrates that HTML without a mismatch, after which @visualci-com/gallery's hydrate()
// has the gallery; unmounting lets it go.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { createSSRApp, h, nextTick } from "vue";
import { renderToString } from "vue/server-renderer";
import { afterEach, describe, expect, it, vi } from "vitest";
import Gallery from "../src/Gallery.js";

const fixtures = join(import.meta.dirname, "../../contract/fixtures");
const url = (name: string) => `https://app.visualci.com/g/acme/${name}.json`;
const golden = (name: string) => readFileSync(join(fixtures, name, "gallery.html"), "utf8");
const app = (props: Record<string, unknown>) => createSSRApp({ render: () => h(Gallery, props as never) });

Object.assign(globalThis, {
  matchMedia: (q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} }),
});
afterEach(() => {
  document.body.innerHTML = "";
});

describe("Gallery", () => {
  for (const name of readdirSync(fixtures).sort()) {
    it(`renders the ${name} fixture's markup`, async () => {
      const options = JSON.parse(readFileSync(join(fixtures, name, "options.json"), "utf8"));
      expect(await renderToString(app({ manifest: url(name), ...options }))).toBe(
        `<div class="vp-raw">${golden(name)}</div>`,
      );
    });
  }

  it("takes options in kebab case too", async () => {
    const html = await renderToString(app({ manifest: url("visualci"), "heading-level": 3, "theme-switch": false }));
    expect(html).toContain('<h3 class="vg-title">');
    expect(html).toContain('data-vg-theme-source="page"');
  });

  it("names the plugin's config when its manifest isn't there", async () => {
    await expect(
      renderToString(app({ manifest: "https://app.visualci.com/g/acme/other/gallery.json" })),
    ).rejects.toThrow("add https://app.visualci.com/g/acme/other/gallery.json to the plugin's manifests");
  });

  it("refuses invalid options, as every renderer does", async () => {
    await expect(renderToString(app({ manifest: url("visualci"), layout: "carousel" }))).rejects.toThrow(
      "gallery option layout is invalid",
    );
  });

  it("hydrates the server's HTML with no mismatch, then lets the gallery go on unmount", async () => {
    const props = { manifest: url("fleetlayer") };
    const container = document.createElement("div");
    container.innerHTML = await renderToString(app(props));
    document.body.append(container);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const client = app(props);
    client.mount(container);
    await nextTick();
    expect(warn).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
    warn.mockRestore();
    error.mockRestore();

    const section = container.querySelector<HTMLElement>("section.vg")!;
    expect(section.dataset.vgTheme).toBe("light");
    section.querySelector<HTMLButtonElement>("[data-vg-dim=theme] [data-vg-set=dark]")!.click();
    expect(section.dataset.vgTheme).toBe("dark");
    client.unmount();
    section.querySelector<HTMLButtonElement>("[data-vg-dim=theme] [data-vg-set=light]")!.click();
    expect(section.dataset.vgTheme).toBe("dark");
  });
});
