// The plugin on its own: it serves each manifest as the virtual module, refuses a config without manifests, and fails
// (so the build does) when a manifest can't be read.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { visualciGallery, type PluginOptions } from "../src/index.js";

const MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json";
const body = readFileSync(join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json"), "utf8");
const serve =
  (text: string, status = 200) =>
  async () =>
    new Response(text, { status });
type Hook = (this: unknown, ...args: unknown[]) => unknown;
const call = (p: ReturnType<typeof visualciGallery>, hook: "buildStart" | "resolveId" | "load", ...args: unknown[]) =>
  (p[hook] as Hook).call({}, ...args);

describe("@visualci-com/gallery-vitepress", () => {
  it("serves each manifest, by URL, as virtual:visualci-gallery", async () => {
    let fetches = 0;
    const p = visualciGallery({ manifests: [MANIFEST], fetch: async () => (fetches++, new Response(body)) });
    await call(p, "buildStart");
    const id = call(p, "resolveId", "virtual:visualci-gallery") as string;
    const code = (await call(p, "load", id)) as string;
    expect(JSON.parse(code.replace(/^export default |;$/g, ""))).toEqual({
      manifests: { [MANIFEST]: JSON.parse(body) },
    });
    expect(fetches).toBe(1);
    expect(await call(p, "load", "/other.js")).toBeUndefined();
  });

  it("bundles the component for the server and keeps it out of pre-bundling", () => {
    const p = visualciGallery({ manifests: [MANIFEST] });
    expect((p.config as () => unknown)()).toEqual({
      ssr: { noExternal: ["@visualci-com/gallery-vitepress"] },
      optimizeDeps: { exclude: ["@visualci-com/gallery-vitepress"] },
    });
  });

  it("refuses a config without manifests", () => {
    expect(() => visualciGallery({} as PluginOptions)).toThrow("set manifests to the gallery manifest URLs");
  });

  it("fails the build when a manifest can't be read", async () => {
    const p = visualciGallery({ manifests: [MANIFEST], attempts: 1, fetch: serve("", 503) });
    await expect(call(p, "buildStart")).rejects.toThrow(`The screenshots gallery couldn't read ${MANIFEST}: HTTP 503`);
  });

  it("keeps a manifest as it was read: the components check what they show", async () => {
    const p = visualciGallery({ manifests: [MANIFEST], fetch: serve('{"groups":[]}') });
    await expect(call(p, "buildStart")).resolves.toBeUndefined();
  });
});
