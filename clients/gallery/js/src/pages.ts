// Path mode's pages (contract/SPEC.md, "Tab URLs"): one page per group at `{tabPaths}/{slug}`, each for a site to build
// with the gallery's `group` set to that page's group, and its own title, description and canonical URL.
import type { Model } from "./model.js";

/** One group's page. */
export interface TabPage {
  /** The group's name: the gallery's `group` option on this page. */
  group: string;
  /** The last segment of its path. */
  slug: string;
  /** `{tabPaths}/{slug}`: its path, and its canonical URL against the site's origin. */
  path: string;
  /** The group's `pageTitle`, else its title. */
  title: string;
  /** The group's `description`, or null. */
  description: string | null;
}

/** Every group's page, in the gallery's order. The first is also what the bare `{tabPaths}` shows (canonical to the
 * first's path). Throws when the model has no `tabPaths`. */
export function tabPages(model: Model): TabPage[] {
  const base = model.tabPaths;
  if (base === null) throw new Error("gallery option tabPaths is needed for one page per group");
  return model.groups.map((g) => ({
    group: g.name,
    slug: g.slug,
    path: `${base}/${g.slug}`,
    title: g.pageTitle ?? g.title,
    description: g.description,
  }));
}
