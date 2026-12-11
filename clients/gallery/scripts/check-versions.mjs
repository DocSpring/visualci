// Every gallery package ships the same version: the server renderers' HTML must match the script that hydrates it,
// and a framework package must use exactly its own release's markup, stylesheet and script. This fails when a
// package's version differs from the library's, or a framework package depends on a gallery package by anything
// but `workspace:*` (which pnpm publishes as that exact version).
import { readFileSync } from "node:fs";

const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const want = JSON.parse(read("js/package.json")).version;
const problems = [];

const versions = {
  "ruby/lib/visualci/gallery/version.rb": /VERSION = ['"]([^'"]+)['"]/,
  "python/pyproject.toml": /^version = "([^"]+)"/m,
  "rust/Cargo.toml": /^version = "([^"]+)"/m,
  "hugo/layouts/_partials/visualci-gallery/version.html": /return "([^"]+)"/,
};
for (const name of ["astro", "react", "docusaurus", "vitepress"]) {
  const pkg = JSON.parse(read(`${name}/package.json`));
  if (pkg.version !== want) problems.push(`${name}/package.json is ${pkg.version}, not ${want}`);
  for (const [dep, range] of Object.entries(pkg.dependencies ?? {})) {
    if (dep.startsWith("@visualci-com/") && range !== "workspace:*") {
      problems.push(`${name}/package.json depends on ${dep} at ${range}, not workspace:* (that exact version)`);
    }
  }
}
for (const [path, pattern] of Object.entries(versions)) {
  const found = read(path).match(pattern)?.[1];
  if (found !== want) problems.push(`${path} is ${found ?? "missing its version"}, not ${want}`);
}
for (const path of ["rust/Cargo.lock", "rust/examples/loco/Cargo.lock"]) {
  const found = read(path).match(/name = "visualci-gallery"\nversion = "([^"]+)"/)?.[1];
  if (found !== want) problems.push(`${path} has visualci-gallery ${found}, not ${want}`);
}
// A Ruby example's lockfile names the path gem's version and the Gemfile's requirement for it; Bundler's frozen
// install (CI) refuses a lockfile whose either one is out of step with the gem.
for (const path of [
  "ruby/examples/rack/Gemfile.lock",
  "ruby/examples/rails/Gemfile.lock",
  "ruby/examples/rails/Gemfile.sprockets.lock",
]) {
  const lock = read(path);
  const gem = lock.match(/^    visualci-gallery \(([^)]+)\)$/m)?.[1];
  const req = lock.match(/^  visualci-gallery \(~> ([^)]+)\)!$/m)?.[1];
  if (gem !== want) problems.push(`${path} has visualci-gallery ${gem}, not ${want}`);
  if (req !== want) problems.push(`${path} requires visualci-gallery ~> ${req}, not ~> ${want}`);
}

if (problems.length) {
  console.error(`The gallery's packages must all be ${want}:\n${problems.map((p) => `- ${p}`).join("\n")}`);
  process.exit(1);
}
console.log(`Every gallery package is ${want}.`);
