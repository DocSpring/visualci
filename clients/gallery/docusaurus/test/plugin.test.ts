// The plugin on its own: it reads each manifest into its global data, refuses a config without manifests, and fails
// (so the build does) when a manifest can't be read.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { LoadContext } from "@docusaurus/types";
import { describe, expect, it } from "vitest";
import plugin, { type GlobalData, type PluginOptions } from "../src/index.js";

const MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json";
const body = readFileSync(join(import.meta.dirname, "../../contract/fixtures/fleetlayer/manifest.json"), "utf8");
const serve =
  (text: string, status = 200) =>
  async () =>
    new Response(text, { status });
const context = {} as LoadContext;

async function content(options: PluginOptions) {
  return (await plugin(context, options).loadContent!()) as GlobalData;
}

describe("@visualci-com/gallery-docusaurus", () => {
  it("reads each manifest, by URL", async () => {
    const data = await content({ manifests: [MANIFEST], fetch: serve(body) });
    expect(data.manifests[MANIFEST]).toEqual(JSON.parse(body));
  });

  it("hands them to the component as global data, and adds the stylesheet", async () => {
    const p = plugin(context, { manifests: [MANIFEST], fetch: serve(body) });
    let set: unknown;
    await p.contentLoaded!({
      content: await p.loadContent!(),
      actions: { setGlobalData: (d: unknown) => (set = d) },
    } as never);
    expect(set).toEqual({ manifests: { [MANIFEST]: JSON.parse(body) } });
    expect(p.getClientModules!()).toEqual([expect.stringMatching(/dist\/gallery\.css$/)]);
  });

  it("refuses a config without manifests", () => {
    expect(() => plugin(context, {} as PluginOptions)).toThrow("set manifests to the gallery manifest URLs");
  });

  it("fails when a manifest can't be read", async () => {
    await expect(content({ manifests: [MANIFEST], attempts: 1, fetch: serve("", 503) })).rejects.toThrow(
      `The screenshots gallery couldn't read ${MANIFEST}: HTTP 503`,
    );
  });

  it("keeps a manifest as it was read: the components check what they show", async () => {
    await expect(content({ manifests: [MANIFEST], fetch: serve('{"groups":[]}') })).resolves.toEqual({
      manifests: { [MANIFEST]: { groups: [] } },
    });
  });
});
