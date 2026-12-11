// @vitest-environment jsdom
// The components' markup is the contract's: for each golden fixture, the server component renders exactly its
// gallery.html (inside one <div>), and React hydrates that HTML without a mismatch, after which @visualci-com/gallery's
// hydrate() has the gallery. A manifest that can't be read, or has nothing to show, throws.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { act } from "react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Gallery, GalleryMarkup } from "../src/index.js";

const fixtures = join(import.meta.dirname, "../../contract/fixtures");
const serve =
  (body: string, status = 200) =>
  async () =>
    new Response(body, { status });
const MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json";

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  matchMedia: (q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} }),
});
afterEach(() => {
  document.body.innerHTML = "";
});

/** What a server renders for the async component: it resolves to the client component's element. */
async function serverHtml(props: Parameters<typeof Gallery>[0]) {
  return renderToString(await Gallery(props));
}

describe("Gallery", () => {
  for (const name of readdirSync(fixtures).sort()) {
    it(`renders the ${name} fixture's markup`, async () => {
      const dir = join(fixtures, name);
      const html = await serverHtml({
        ...JSON.parse(readFileSync(join(dir, "options.json"), "utf8")),
        manifest: MANIFEST,
        fetch: serve(readFileSync(join(dir, "manifest.json"), "utf8")),
      });
      expect(html).toBe(`<div>${readFileSync(join(dir, "gallery.html"), "utf8")}</div>`);
    });
  }

  it("fails when the manifest can't be read", async () => {
    await expect(serverHtml({ manifest: MANIFEST, attempts: 1, fetch: serve("", 503) })).rejects.toThrow(
      `The screenshots gallery couldn't read ${MANIFEST}: HTTP 503`,
    );
  });

  it("fails when the manifest has nothing to show", async () => {
    await expect(serverHtml({ manifest: MANIFEST, fetch: serve('{"groups":[]}') })).rejects.toThrow(/can't show/);
  });
});

describe("GalleryMarkup", () => {
  const html = readFileSync(join(fixtures, "fleetlayer/gallery.html"), "utf8");

  it("hydrates the server's HTML with no mismatch, then lets the gallery go on unmount", async () => {
    const container = document.createElement("div");
    container.innerHTML = renderToString(<GalleryMarkup html={html} />);
    document.body.append(container);
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const recoverable: unknown[] = [];
    let root!: ReturnType<typeof hydrateRoot>;
    await act(async () => {
      root = hydrateRoot(container, <GalleryMarkup html={html} />, { onRecoverableError: (e) => recoverable.push(e) });
    });
    expect(recoverable).toEqual([]);
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();

    const section = container.querySelector<HTMLElement>("section.vg")!;
    expect(section.dataset.vgTheme).toBe("light");
    section.querySelector<HTMLButtonElement>("[data-vg-dim=theme] [data-vg-set=dark]")!.click();
    expect(section.dataset.vgTheme).toBe("dark");

    await act(async () => root.unmount());
    // The listeners went with the component: a click on a detached gallery changes nothing.
    section.querySelector<HTMLButtonElement>("[data-vg-dim=theme] [data-vg-set=light]")!.click();
    expect(section.dataset.vgTheme).toBe("dark");
  });
});
