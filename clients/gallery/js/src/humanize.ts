// A screen's title made from its key, when neither the screens option nor the manifest gives one (contract/SPEC.md,
// "Screens").

/** `["billing", "free"]` → "Billing, free"; `["newSession"]` → "New session"; `["iOSSettings"]` → "iOS settings". */
export function humanize(segments: string[]): string {
  const words = (s: string) =>
    s
      // camelCase and acronyms into words (newSession, APIKeys), keeping iOS and iPhone whole.
      .replace(/(^|[^A-Za-z0-9])([a-z])([A-Z])/g, "$1$2\u001f$3")
      .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
      .replace(/([A-Z])([A-Z][a-z])/g, "$1 $2")
      .replaceAll("\u001f", "")
      .replace(/[-_ ]+/g, " ")
      .replace(/^ +| +$/g, "");
  let lead = true;
  // Sentence case: a capitalised word after the first is lower-cased (Session); acronyms and iOS stay.
  const text = segments
    .map((s) =>
      words(s)
        .split(" ")
        .map((w) => {
          const keep = lead || !/^[A-Z][a-z0-9]+$/.test(w);
          if (w !== "") lead = false;
          return keep ? w : w.toLowerCase();
        })
        .join(" "),
    )
    .join(", ");
  const first = text.codePointAt(0);
  // A first word with a capital after its first letter (iOS, iPhone, eBay) keeps its case.
  if (first === undefined || /^[^ ,]+?[A-Z]/.test(text)) return text;
  const head = String.fromCodePoint(first);
  return head.toUpperCase() + text.slice(head.length);
}

/** Each screen key's title and caption from its items (visualci.yml's gallery.entries): the first non-empty string
 * `title` and `description`, which the screens option's come before. */
export function screenWords(items: [{ title?: unknown; description?: unknown }, string][]) {
  const out = new Map<string, { title?: string; caption?: string }>();
  const text = (v: unknown) => (typeof v === "string" && v !== "" ? v : undefined);
  for (const [item, key] of items) {
    const words = out.get(key) ?? {};
    out.set(key, words);
    words.title ??= text(item.title);
    words.caption ??= text(item.description);
  }
  return out;
}
