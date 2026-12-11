// Path mode for Next.js's app router: one static page per group of the gallery, from an optional catch-all route such
// as app/screenshots/[[...group]]/page.tsx (generateStaticParams, generateMetadata and the page itself):
//
//   export const generateStaticParams = () => galleryParams(gallery);
//   export const generateMetadata = async ({ params }) => galleryMetadata(gallery, (await params).group?.[0]);
//   <Gallery {...gallery} group={(await params).group?.[0]} />   (the group by its slug, the path's last segment)
//
// Every group gets `{tabPaths}/{slug}`; the bare `{tabPaths}` shows the first group, its canonical URL the first's page.
import { buildModel, loadManifest, tabPages, type LoadOptions, type TabPage } from "@visualci-com/gallery/render";

/** The gallery's options, with the pages' base. */
export type GalleryPagesOptions = LoadOptions & { tabPaths: string };

/** generateStaticParams' entries for an optional catch-all `[[...group]]`: the bare path, then a page per group. */
export async function galleryParams(options: GalleryPagesOptions): Promise<{ group: string[] }[]> {
  return [{ group: [] }, ...(await pages(options)).map((page) => ({ group: [page.slug] }))];
}

/** The metadata of the page for a group's slug (undefined: the bare path, which shows the first group): its title,
 * description and canonical URL (a path, against the root layout's `metadataBase`). */
export async function galleryMetadata(options: GalleryPagesOptions, slug: string | undefined) {
  const all = await pages(options);
  const page = all.find((p) => p.slug === slug) ?? all[0];
  return {
    title: page.title,
    ...(page.description === null ? {} : { description: page.description }),
    alternates: { canonical: page.path },
  };
}

const pages = async (options: GalleryPagesOptions): Promise<TabPage[]> =>
  tabPages(buildModel(await loadManifest(options), options));
