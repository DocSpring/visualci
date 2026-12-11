// Path mode for VitePress (contract/SPEC.md, "Tab URLs"): a page per group from one dynamic route,
// shots/[group].md (`<Gallery v-bind="$params.gallery" />`) and its paths loader shots/[group].paths.ts
// (`export default { paths: () => galleryPaths({ manifest, tabPaths: "/shots" }) }`), with each page's title,
// description and canonical URL set in the config's transformPageData (galleryPageData). Every group gets
// `{tabPaths}/{slug}`; the bare `{tabPaths}` (`[group]` = index) shows the first, its canonical URL the first's page.
import {
  buildModel,
  loadManifest,
  tabPages,
  type LoadOptions,
  type Options,
  type TabPage,
} from "@visualci-com/gallery/render";

/** A page's params: its group's page, and the Gallery's props for it (`v-bind="$params.gallery"`). */
export interface GalleryParams extends TabPage {
  group: string;
  gallery: Options & { manifest: string };
}

export async function galleryPaths(options: LoadOptions & { tabPaths: string }): Promise<{ params: GalleryParams }[]> {
  // The props go into the page's data: everything but how the manifest is read (a fetch can't be serialized).
  const { fetch: _fetch, timeout: _timeout, attempts: _attempts, ref: _ref, ...gallery } = options;
  const pages = tabPages(buildModel(await loadManifest(options), options));
  const params = (slug: string, page: TabPage) => ({
    params: { ...page, group: slug, gallery: { ...gallery, group: page.group } },
  });
  return [params("index", pages[0]), ...pages.map((page) => params(page.slug, page))];
}

interface PageData {
  title: string;
  titleTemplate?: string | boolean;
  description: string;
  frontmatter: Record<string, unknown>;
  params?: Record<string, unknown>;
}

/** For the config's transformPageData: a gallery page's title (as it is, with no site title after it: the gallery
 * sets the same one when the reader switches tabs), description and canonical URL against `site`
 * (`https://acme.example`). Other pages are left alone. */
export function galleryPageData(pageData: PageData, site: string) {
  const params = pageData.params as GalleryParams | undefined;
  if (!params?.gallery || typeof params.path !== "string") return;
  pageData.title = params.title;
  pageData.titleTemplate = false;
  if (params.description !== null) pageData.description = params.description;
  const head = (pageData.frontmatter.head as unknown[] | undefined) ?? [];
  pageData.frontmatter.head = [...head, ["link", { rel: "canonical", href: site.replace(/\/$/, "") + params.path }]];
}
