// The contract's golden fixtures (../contract): every renderer must turn each fixture's manifest.json and
// options.json into exactly its model.json and gallery.html. UPDATE_GOLDEN=1 rewrites them from this, the reference
// implementation; review the diff before committing it.
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { buildModel, render, type Manifest, type Options } from "../src/render-entry.js";

const contract = join(import.meta.dirname, "../../contract");
const fixtures = join(contract, "fixtures");
const update = process.env.UPDATE_GOLDEN === "1";
const read = (path: string) => JSON.parse(readFileSync(path, "utf8"));

describe("golden fixtures", () => {
  const names = readdirSync(fixtures).sort();
  it("has fixtures", () => expect(names.length).toBeGreaterThan(0));
  for (const name of names) {
    it(name, () => {
      const dir = join(fixtures, name);
      const model = buildModel(
        read(join(dir, "manifest.json")) as Manifest,
        read(join(dir, "options.json")) as Options,
      );
      const html = render(model);
      const modelJson = JSON.stringify(model, null, 2) + "\n";
      if (update) {
        writeFileSync(join(dir, "model.json"), modelJson);
        writeFileSync(join(dir, "gallery.html"), html);
      }
      expect(existsSync(join(dir, "model.json")), `${name}/model.json is missing: run UPDATE_GOLDEN=1 pnpm test`).toBe(
        true,
      );
      expect(modelJson).toBe(readFileSync(join(dir, "model.json"), "utf8"));
      expect(html).toBe(readFileSync(join(dir, "gallery.html"), "utf8"));
    });
  }
});

/** A refusal's message, exactly: every renderer words it the same (`<name>.message` beside `<name>.json`). */
function refuses(dir: string, name: string, run: () => unknown) {
  let message = "";
  try {
    run();
  } catch (e) {
    message = (e as Error).message;
  }
  expect(message, "it must be refused").not.toBe("");
  const file = join(dir, name.replace(/\.json$/, ".message"));
  if (update) writeFileSync(file, message + "\n");
  expect(message + "\n").toBe(readFileSync(file, "utf8"));
}

describe("options every renderer refuses (with the visualci fixture's manifest)", () => {
  const dir = join(contract, "option-errors");
  const manifest = read(join(fixtures, "visualci", "manifest.json")) as Manifest;
  for (const name of readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .sort()) {
    it(name, () => refuses(dir, name, () => buildModel(manifest, read(join(dir, name)) as Options)));
  }
});

describe("manifests that can't be shown", () => {
  const dir = join(contract, "errors");
  for (const name of readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .sort()) {
    it(name, () => refuses(dir, name, () => buildModel(read(join(dir, name)) as Manifest, {})));
  }
});
