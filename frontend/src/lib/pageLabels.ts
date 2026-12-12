import type { PageRow } from "../api/types";
import type { Tone } from "../components/ui";
import { n, plural } from "./format";

const textDiffers = (p: PageRow) => p.text_diff.some((l) => l.tag !== " ");

/** The page's pill. A page whose PDF changed but draws the same pixels says what differed: "text changed" (a change to
 * review, such as an invisible OCR layer redone; builds before 8 Dec 2026 called it unchanged) or "same pixels". */
export function opLabel(p: PageRow) {
  // Left out by `pages` in visualci.yml: it differs, but nobody asked for it to be compared
  if (p.state === "not_compared") return "not compared";
  if (p.op === "changed") {
    if (p.state === "changed" && !p.diff && textDiffers(p))
      return "text changed";
    if (p.state === "changed" && p.diff?.size_changed) return "size changed";
    if (p.state === "variant") return "matches an accepted version";
    if (p.state === "ignored") return "ignored";
    if (p.state === "within_threshold") return "in threshold";
    if (p.state === "masked") return "masked";
    if (p.state === "within_tolerance") return "within tolerance";
    if (p.state === "unchanged")
      return textDiffers(p) ? "text changed" : "same pixels";
    return "changed";
  }
  return p.op;
}

/** The page's pill with, for a page within tolerance, how close it came: "within tolerance · 37 px of 200", or
 * "· 0.29% of 0.5%" when the limit is a percentage (sc-10700), and "· 1 px of 4, the default" under the few pixels a
 * screenshot is allowed when nothing sets a tolerance. */
export function pillLabel(p: PageRow) {
  const d = p.diff;
  if (p.state !== "within_tolerance" || !d || !p.max_changed) return opLabel(p);
  const amount = toleranceAmount(
    d.changed_pixels,
    d.changed_fraction,
    p.max_changed,
  );
  return `within tolerance · ${amount}${p.max_changed_default ? ", the default" : ""}`;
}

/** Changed pixels against a `max_changed` limit: "37 px of 200", or "0.29% of 0.5%". */
function toleranceAmount(pixels: number, fraction: number, limit: string) {
  if (limit.endsWith("%"))
    return `${Number((fraction * 100).toPrecision(2))}% of ${limit}`;
  return `${n(pixels)} px of ${n(Number.parseInt(limit, 10))}`;
}

const opTone: Record<PageRow["op"], Tone> = {
  changed: "changed",
  inserted: "added",
  removed: "removed",
  unchanged: "neutral",
};

/** The page's operation as shown: a changed page that draws the same pixels shows as unchanged, and so does a page
 * `pages` in visualci.yml left out (its pill says "not compared"). */
export function shownOp(p: PageRow): PageRow["op"] {
  return (p.op === "changed" && p.state === "unchanged") ||
    p.state === "not_compared"
    ? "unchanged"
    : p.op;
}

/** States of a page that drew differently but shows no change: what differed was masked out, or someone ignored it. */
const noChange: PageRow["state"][] = ["masked", "ignored", "not_compared"];

/**
 * Whether a document's page starts folded: it shows no change (unchanged, or changed only where it's masked or
 * ignored) while another page has a change to look at, so that change is the first page open. Its pill still shows.
 */
export function startsCollapsed(p: PageRow, pages: PageRow[]): boolean {
  const quiet = (q: PageRow) =>
    shownOp(q) === "unchanged" || noChange.includes(q.state);
  return quiet(p) && pages.some((q) => !quiet(q));
}

export function pageTone(p: PageRow): Tone {
  if (p.state === "within_tolerance") return "info";
  return opTone[shownOp(p)];
}

// States of a page that differs but needs no review: its change was masked, ignored, within the threshold or the
// tolerance, matched an approved variant, or `pages` left it out.
const passed: PageRow["state"][] = [
  "ignored",
  "variant",
  "within_threshold",
  "masked",
  "within_tolerance",
  "not_compared",
];

/** A document's page count in its header, worded as the build's list words it: "1 page changed", "2 of 3 pages
 * changed", "1 page within tolerance", "1 of 3 pages changed, 1 within tolerance". Only a page that needs review has
 * changed. Pages that differ but `pages` in visualci.yml left out are counted after: "1 of 200 pages changed, 196 not
 * compared". An image has no pages, so its header shows no count. */
export function pageCount(pages: PageRow[]): string {
  return pageCountOf({
    total: pages.length,
    differ: pages.filter(
      (p) => shownOp(p) !== "unchanged" && !passed.includes(p.state),
    ).length,
    tolerated: pages.filter((p) => p.state === "within_tolerance").length,
    skipped: pages.filter((p) => p.state === "not_compared").length,
  });
}

/** [`pageCount`] from the counts alone: the build page's rows, which have no page rows, say the same. */
export function pageCountOf({
  total,
  differ,
  tolerated,
  skipped,
}: {
  total: number;
  differ: number;
  tolerated: number;
  skipped: number;
}): string {
  const of = (count: number) =>
    total === 1
      ? plural(count, "page")
      : `${n(count)} of ${plural(total, "page")}`;
  const parts = differ ? [`${of(differ)} changed`] : [];
  if (tolerated)
    parts.push(
      parts.length
        ? `${n(tolerated)} within tolerance`
        : `${of(tolerated)} within tolerance`,
    );
  if (skipped)
    parts.push(
      parts.length
        ? `${n(skipped)} not compared`
        : `${of(skipped)} not compared`,
    );
  return parts.length ? parts.join(", ") : plural(total, "page");
}

/** The pixels changed on the pages `max_changed` let through, or undefined when it let none through. */
export function toleratedPixels(pages: PageRow[]): number | undefined {
  const tolerated = pages.filter((p) => p.state === "within_tolerance");
  return tolerated.length
    ? tolerated.reduce((sum, p) => sum + (p.diff?.changed_pixels ?? 0), 0)
    : undefined;
}

/** " page 3" for a PDF's page, nothing for an image (alt text and labels read "name, base"). */
export function pageWords(p: PageRow, kind: string) {
  return kind === "image" ? "" : ` ${pageTitle(p).toLowerCase()}`;
}

export function pageTitle(p: PageRow) {
  const b = p.base_index != null ? p.base_index + 1 : null;
  const h = p.head_index != null ? p.head_index + 1 : null;
  if (p.op === "inserted") return `Page ${h}`;
  if (p.op === "removed") return `Page ${b}`;
  return b === h ? `Page ${h}` : `Page ${b} → ${h}`;
}
