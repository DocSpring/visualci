// Run when the site builds: node build.mjs
// load() throws when the manifest can't be read, so the build fails rather than shipping an empty page.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { build } from "esbuild";
import { load, render } from "@visualci-com/gallery/render";

const model = await load({
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  screens: {
    overview: { title: "Overview", caption: "Everything at a glance." },
  },
  order: ["overview"],
});

const page = readFileSync("src/screenshots.html", "utf8").replace("<!-- gallery -->", render(model));
mkdirSync("dist", { recursive: true });
writeFileSync("dist/screenshots.html", page);

// client.ts and the stylesheet it imports, bundled as dist/assets/client.js and dist/assets/client.css.
await build({ entryPoints: ["client.ts"], bundle: true, format: "esm", outdir: "dist/assets" });
