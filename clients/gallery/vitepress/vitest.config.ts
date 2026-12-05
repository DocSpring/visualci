// The tests' Vite has the plugin, with every contract fixture's manifest served by a stub fetch at
// https://app.visualci.com/g/acme/<fixture>.json, so the component's virtual module is the real one.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { defineConfig } from "vitest/config";
import { visualciGallery } from "./src/index.js";

const fixtures = join(import.meta.dirname, "../contract/fixtures");
const names = readdirSync(fixtures).sort();
const url = (name: string) => `https://app.visualci.com/g/acme/${name}.json`;

export default defineConfig({
  plugins: [
    visualciGallery({
      manifests: names.map(url),
      fetch: async (input) => {
        const name = String(input).replace(/^.*\/acme\/|\.json$/g, "");
        return new Response(readFileSync(join(fixtures, name, "manifest.json")));
      },
    }),
  ],
  test: { include: ["test/**/*.test.ts"] },
});
