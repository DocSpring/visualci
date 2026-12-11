// Path mode for Astro: one static page per group of the gallery, from a rest route such as
// src/pages/screenshots/[...group].astro:
//
//   export const getStaticPaths = () => galleryPaths({ manifest: "https://…/gallery.json", tabPaths: "/screenshots" });
//   const page = Astro.props as GalleryPage; // {group, slug, path, title, description, gallery}
//   <Layout title={page.title} description={page.description} canonical={new URL(page.path, Astro.site)}>
//     <Gallery {...page.gallery} />
//
// Every group gets `{tabPaths}/{slug}`; the bare `{tabPaths}` shows the first group, its canonical URL the first's page.
// The options go in getStaticPaths itself, since Astro runs it apart from the page: each page's props carry them back
// (`gallery`, with that page's `group`).
import { buildModel, loadManifest, tabPages, type LoadOptions, type TabPage } from "@visualci-com/gallery/render";

/** A page's props: its group's page, and the Gallery's props for it. */
export interface GalleryPage extends TabPage {
  gallery: LoadOptions;
}

/** One entry of getStaticPaths: `params.group` is the slug, undefined for the bare path. */
export interface GalleryPath {
  params: { group: string | undefined };
  props: GalleryPage;
}

export async function galleryPaths(options: LoadOptions & { tabPaths: string }): Promise<GalleryPath[]> {
  const pages = tabPages(buildModel(await loadManifest(options), options)).map((page) => ({
    ...page,
    gallery: { ...options, group: page.group },
  }));
  return [
    { params: { group: undefined }, props: pages[0] },
    ...pages.map((page) => ({ params: { group: page.slug }, props: page })),
  ];
}
