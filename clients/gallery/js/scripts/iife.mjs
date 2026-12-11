// dist/gallery.iife.js: the whole library in one ES5 file that sets window.VisualCIGallery, for sites without a
// bundler (DocSpring's Sprockets pages, where old Safari still has visitors). esbuild bundles it, TypeScript lowers it
// to ES5, esbuild minifies it (the CDN serves this file as it is), and acorn checks that nothing newer than ES5 is left.
import { build, transform } from "esbuild";
import { parse } from "acorn";
import ts from "typescript";
import { writeFileSync } from "node:fs";

const bundled = await build({
  entryPoints: ["src/index.ts"],
  bundle: true,
  format: "iife",
  globalName: "VisualCIGallery",
  target: "es2017",
  write: false,
});
const { outputText } = ts.transpileModule(bundled.outputFiles[0].text, {
  compilerOptions: { target: ts.ScriptTarget.ES5, allowJs: true, downlevelIteration: true, removeComments: false },
});
// One function around it all, so TypeScript's helpers stay out of the page's globals and its "use strict" stays out
// of whatever a site concatenates it with; the library is set on window by name.
const wrapped = `(function () {\n${outputText}\nwindow.VisualCIGallery = VisualCIGallery;\n})();\n`;
// Minified as ES5 input: esbuild only shortens it, so nothing newer creeps in (acorn checks below).
const { code: minified } = await transform(wrapped, { minify: true, target: "es5", legalComments: "none" });
const code = "/*! @visualci-com/gallery | Apache-2.0 | https://visualci.com/docs/gallery/ */\n" + minified;
parse(code, { ecmaVersion: 5 });
writeFileSync("dist/gallery.iife.js", code);
console.log(`dist/gallery.iife.js: ${code.length} bytes, ES5`);
