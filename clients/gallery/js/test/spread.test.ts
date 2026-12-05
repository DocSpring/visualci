// No array or call spread (`[...x]`, `f(...x)`) in the library's source. Bundlers that transpile dependencies in loose
// mode (Docusaurus's Babel, for one) turn `[...map]` into `[].concat(map)`, which keeps a Map or an iterator as one
// element, and buildModel then threw in the browser. `Array.from(x)` is the same everywhere. Object spreads are fine.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import ts from "typescript";
import { expect, it } from "vitest";

const src = join(import.meta.dirname, "../src");

it("uses Array.from, never an array or call spread", () => {
  const found: string[] = [];
  for (const name of readdirSync(src).filter((f) => f.endsWith(".ts"))) {
    const file = ts.createSourceFile(name, readFileSync(join(src, name), "utf8"), ts.ScriptTarget.Latest, true);
    const visit = (node: ts.Node) => {
      if (ts.isSpreadElement(node)) {
        const { line } = file.getLineAndCharacterOfPosition(node.getStart());
        found.push(`${name}:${line + 1} ${node.getText()}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(file);
  }
  expect(found, "spread in js/src: use Array.from (loose transpilers break spreads of Maps and iterators)").toEqual([]);
});
