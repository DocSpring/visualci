// The `dimensions` option: its checks (contract/SPEC.md, "Validation") and the dimensions it resolves to.
import {
  DEFAULT_DIMENSIONS,
  DIGITS,
  KEY,
  isObject,
  isSize,
  isString,
  opt,
  type Dimension,
  type DimensionOptions,
  type Missing,
} from "./model.js";

const MISSING: Missing[] = ["error", "hide", "first"];
/** The `dimensions` option's shape (contract/SPEC.md, "Validation"). */
function checkDimensions(list: unknown): boolean {
  if (!Array.isArray(list)) return false;
  const keys = new Set<string>();
  const valueKeys = new Set<string>();
  // Not only digits (a width), and not ending in "2x" (a name's last "2x" marks a high-density copy).
  const valueKey = (k: unknown) =>
    isString(k) && KEY.test(k as string) && !DIGITS.test(k as string) && !/(^|-)2x$/.test(k as string);
  for (const d of list) {
    if (!isObject(d) || !Object.keys(d).every((k) => ["key", "label", "missing", "values"].includes(k))) return false;
    if (!isString(d.key) || !KEY.test(d.key as string) || keys.has(d.key as string)) return false;
    keys.add(d.key as string);
    const builtIn = d.key === "theme" || d.key === "size";
    if (d.label !== undefined && d.label !== null && !isString(d.label)) return false;
    if (d.missing !== undefined && d.missing !== null && !MISSING.includes(d.missing as Missing)) return false;
    if (d.values === undefined || d.values === null) {
      if (!builtIn) return false;
      continue;
    }
    if (!Array.isArray(d.values) || d.values.length === 0) return false;
    for (const v of d.values) {
      if (!isObject(v) || !Object.keys(v).every((k) => ["key", "label", "below"].includes(k))) return false;
      if (!valueKey(v.key) || valueKeys.has(v.key as string)) return false;
      valueKeys.add(v.key as string);
      if (v.label !== undefined && v.label !== null && !isString(v.label)) return false;
      if (v.below !== undefined && v.below !== null && (d.key !== "size" || !isSize(v.below))) return false;
    }
    if (d.key === "size" && !d.values.some((v) => !isObject(v) || v.below === undefined || v.below === null))
      return false;
  }
  // The built-in values a dimension doesn't replace still count.
  for (const d of DEFAULT_DIMENSIONS) {
    if (list.some((x) => isObject(x) && x.key === d.key && Array.isArray(x.values))) continue;
    for (const v of d.values) {
      if (valueKeys.has(v.key)) return false;
      valueKeys.add(v.key);
    }
  }
  return true;
}

/** The `dimensions` option, checked and resolved: the built-in dimensions with its changes, then its own. */
export function dimensionsOption(value: unknown): Dimension[] {
  return resolveDimensions(opt<DimensionOptions[]>(value as DimensionOptions[], checkDimensions, "dimensions"));
}

/** The built-in dimensions with the option's changes, then the option's own. */
function resolveDimensions(list: DimensionOptions[] | undefined): Dimension[] {
  const given = list ?? [];
  const resolve = (d: DimensionOptions, base: Dimension | undefined): Dimension => ({
    key: d.key,
    label: d.label ?? base?.label ?? d.key,
    missing: d.missing ?? base?.missing ?? "first",
    values: d.values
      ? d.values.map((v) => ({ key: v.key, label: v.label ?? v.key, below: v.below ?? null, shape: null }))
      : base!.values.map((v) => ({ ...v })),
  });
  const out = DEFAULT_DIMENSIONS.map((base) => {
    const d = given.find((x) => x.key === base.key);
    return d ? resolve(d, base) : { ...base, values: base.values.map((v) => ({ ...v })) };
  });
  for (const d of given) if (!DEFAULT_DIMENSIONS.some((base) => base.key === d.key)) out.push(resolve(d, undefined));
  return out;
}
