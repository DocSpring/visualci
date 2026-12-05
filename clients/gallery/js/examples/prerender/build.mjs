// Run when the site builds: node build.mjs
// load() throws when the manifest can't be read, so the build fails rather than shipping an empty page.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { load, render } from "visualci-gallery/render";

const model = await load({
  manifest: "https://app.visualci.com/g/acme/web.json",
  screens: {
    overview: { title: "Overview", caption: "Everything at a glance." },
  },
  order: ["overview"],
});

const page = readFileSync("src/screenshots.html", "utf8").replace("<!-- gallery -->", render(model));
mkdirSync("dist", { recursive: true });
writeFileSync("dist/screenshots.html", page);
