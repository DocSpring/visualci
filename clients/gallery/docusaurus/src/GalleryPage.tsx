// @visualci-com/gallery-docusaurus/GalleryPage: the page the plugin's `pages` option adds for each group of a gallery (path
// mode, contract/SPEC.md "Tab URLs"): the site's layout, the group's title, description and canonical URL, and the
// gallery with that group's tab shown. Not for use on its own.
import Head from "@docusaurus/Head";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import Layout from "@theme/Layout";
import type { TabPage } from "@visualci-com/gallery/render";
import Gallery, { type GalleryProps } from "./Gallery.js";

export interface GalleryPageProps {
  page: TabPage;
  gallery: GalleryProps;
}

export default function GalleryPage({ page, gallery }: GalleryPageProps) {
  const { siteConfig } = useDocusaurusContext();
  const canonical = siteConfig.url + siteConfig.baseUrl.replace(/\/$/, "") + page.path;
  // The title as it is, with no " | site" after it: the gallery sets the same one when the reader switches tabs.
  return (
    <Layout>
      <Head>
        <title>{page.title}</title>
        {page.description !== null && <meta name="description" content={page.description} />}
        {page.description !== null && <meta property="og:description" content={page.description} />}
        <link rel="canonical" href={canonical} />
      </Head>
      <main className="container margin-vert--lg">
        <Gallery {...gallery} />
      </main>
    </Layout>
  );
}
