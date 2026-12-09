// Moves every gallery package to a new version in one go (README "Releasing", step 1), lockfiles included:
//
//   node scripts/bump-version.mjs 0.10.2      (from clients/gallery; then add a changelog entry)
//
// The old version is js/package.json's. Every tracked file under clients/gallery and frontend/content/docs/gallery
// that names it is rewritten (the packages, the examples, their tests and the docs), except pnpm-lock.yaml (whose
// gallery packages are workspace links) and the contract. The lockfiles get only their gallery entries: Cargo.lock's
// visualci-gallery package, and each Ruby example's path gem and its requirement (`visualci-gallery (X)` and
// `visualci-gallery (~> X)!`), which is what `bundle lock` writes for a path gem's new version. Then it runs
// check-versions.mjs, and lists the lines it changed outside the packages' own version fields for a read before
// committing: a line naming the old version for another reason (a dependency at the same number) needs putting back.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const gallery = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(gallery, "../..");
const next = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(next ?? "")) {
  console.error("usage: node scripts/bump-version.mjs <major.minor.patch>");
  process.exit(2);
}
const old = JSON.parse(readFileSync(join(gallery, "js/package.json"), "utf8")).version;
if (old === next) {
  console.error(`The gallery is already ${next}.`);
  process.exit(2);
}
const esc = old.replace(/\./g, "\\.");
// The old version on its own, not inside a longer one (0.10.0 in 10.10.0 or 0.10.01).
const whole = new RegExp(`(?<![\\d.])${esc}(?![\\d])`, "g");

const tracked = execFileSync(
  "git",
  ["grep", "-l", "-F", old, "--", "clients/gallery", "frontend/content/docs/gallery"],
  { cwd: repo, encoding: "utf8" },
)
  .split("\n")
  .filter(Boolean);

const locks = {
  "Cargo.lock": (s) => s.replace(new RegExp(`(name = "visualci-gallery"\\nversion = )"${esc}"`, "g"), `$1"${next}"`),
  "Gemfile.lock": (s) =>
    s
      .replace(new RegExp(`visualci-gallery \\(${esc}\\)`, "g"), `visualci-gallery (${next})`)
      .replace(new RegExp(`visualci-gallery \\(~> ${esc}\\)`, "g"), `visualci-gallery (~> ${next})`),
};
const lockKind = (path) =>
  path.endsWith("Cargo.lock") ? "Cargo.lock" : /\/Gemfile[^/]*\.lock$/.test(path) ? "Gemfile.lock" : null;

const changed = [];
for (const path of tracked) {
  if (path.endsWith("pnpm-lock.yaml") || path.startsWith("clients/gallery/contract/")) continue;
  const file = join(repo, path);
  const before = readFileSync(file, "utf8");
  const kind = lockKind(path);
  const after = kind ? locks[kind](before) : before.replace(whole, next);
  if (after === before) continue;
  writeFileSync(file, after);
  const was = before.split("\n");
  after.split("\n").forEach((line, i) => line !== was[i] && changed.push(`${path}:${i + 1}: ${line.trim()}`));
}

console.log(`${old} → ${next}: ${new Set(changed.map((c) => c.split(":")[0])).size} files.`);
const own = /"version": "|^version = "|VERSION = '|return "/;
for (const line of changed) if (!own.test(line.split(": ").slice(1).join(": "))) console.log(`  ${line}`);
execFileSync("node", [join(gallery, "scripts/check-versions.mjs")], { stdio: "inherit" });
