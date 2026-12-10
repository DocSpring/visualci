// The page's URL as the gallery shows it (contract/SPEC.md, "Deep links" and "Tab URLs"): the hash that names the
// tab, the open screen and the values chosen, and in path mode each tab's own page. Hydrate decides what to show;
// this reads and writes the URL and the page's head.

/** What a hash names, split: `#{id}[@{version}][/{parts}…][?{pairs}]`, each part decoded. */
export interface Hash {
  named: string;
  version: string | undefined;
  parts: string[];
  pairs: [string, string | undefined][];
}

const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return "";
  }
};

export function parseHash(hash: string): Hash {
  const [path, query = ""] = hash.replace(/^#/, "").split("?", 2);
  const parts = path.split("/").map(decode);
  const [named, version] = (parts.shift() ?? "").split("@", 2);
  const pairs = query
    .split("&")
    .filter(Boolean)
    .map((pair) => pair.split("=", 2).map(decode) as [string, string | undefined]);
  return { named, version, parts, pairs };
}

/** The hash for what the gallery shows; `""` when it names nothing but the gallery, and the tab's slug alone when
 * it names only a tab. */
export function hashFor(
  id: string,
  version: string | null,
  tab: string | null,
  screen: string | null,
  pairs: [string, string][],
): string {
  if (version === null && screen === null && pairs.length === 0) return tab ?? "";
  let hash = id + (version === null ? "" : "@" + version);
  if (tab !== null) hash += "/" + tab;
  if (screen !== null) hash += "/" + encodeURIComponent(screen).replace(/%2F/g, "/");
  if (pairs.length > 0) hash += "?" + pairs.map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join("&");
  return hash;
}

/** A path without its trailing `/`s, so `/screenshots/web/` and `/screenshots/web` are the same page. */
export const trimPath = (path: string) => path.replace(/\/+$/, "") || "/";

/** A tab link's path, or null for a tab that's a button. */
export const pathOf = (tab: HTMLElement): string | null =>
  tab instanceof HTMLAnchorElement ? trimPath(new URL(tab.href, location.href).pathname) : null;

/** The page's head for a tab in path mode: its title, its description and its canonical URL. */
export function showPage(tab: HTMLElement) {
  if (!(tab instanceof HTMLAnchorElement)) return;
  const title = tab.getAttribute("data-vg-page-title");
  if (title !== null) document.title = title;
  const description = tab.getAttribute("data-vg-page-description");
  if (description !== null) document.querySelector('meta[name="description"]')?.setAttribute("content", description);
  document.querySelector('link[rel="canonical"]')?.setAttribute("href", new URL(tab.href, location.href).href);
}

/** Tab choices a second apart or more are each an entry in the history; closer ones (arrow keys running through the
 * tabs) replace the last. */
const RUN_MS = 1000;
let lastPush = -Infinity;

/** Moves the URL to `path` (null: the page's own) with `hash`, adding a history entry when `push`. Where the page
 * can't change its URL (about:blank, a sandboxed frame), it stays as it is: the gallery works the same. */
export function moveTo(path: string | null, hash: string, push: boolean) {
  const url = new URL(location.href);
  if (path !== null) url.pathname = path;
  url.hash = hash;
  if (url.href === location.href) return;
  const now = Date.now();
  try {
    if (push && now - lastPush >= RUN_MS) history.pushState(history.state, "", url.href);
    else history.replaceState(history.state, "", url.href);
  } catch {
    return;
  }
  if (push) lastPush = now;
}
