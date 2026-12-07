// What a manifest item gives its variant beyond its size: the placeholders shown until its image loads (contract/SPEC.md,
// "Input"). Pure, like the model that uses it.

/** An item's `color` when it's `#rrggbb` (in either case), lower-cased; anything else is ignored, never an error. */
export function colorOf(value: unknown): string | null {
  return typeof value === "string" && /^#[0-9A-Fa-f]{6}$/.test(value) ? value.toLowerCase() : null;
}

/** An item's `thumbhash` when it's standard padded base64 of 5 to 75 bytes (8 to 100 characters); anything else is
 * ignored, never an error. */
export function thumbhashOf(value: unknown): string | null {
  return typeof value === "string" &&
    value.length >= 8 &&
    value.length <= 100 &&
    /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value)
    ? value
    : null;
}
