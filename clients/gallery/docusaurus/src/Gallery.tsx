// @visualci-com/gallery-docusaurus/Gallery: the component, in MDX or a React page. Its manifest must be one of the
// plugin's `manifests`, read when the site built; the props are the gallery's options, passed through as they are.
// Docusaurus renders it into each page's HTML, and @visualci-com/gallery's hydrate() brings it to life in the browser,
// again after each client-side navigation.
//
//   import Gallery from "@visualci-com/gallery-docusaurus/Gallery";
//   <Gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" title={null} />
import { usePluginData } from "@docusaurus/useGlobalData";
import { useMemo } from "react";
import { buildModel, render, type Options } from "@visualci-com/gallery/render";
import { GalleryMarkup } from "@visualci-com/gallery-react/client";
import type { GlobalData } from "./index.js";

export interface GalleryProps extends Options {
  /** The manifest's URL, as it appears in the plugin's `manifests`. */
  manifest: string;
}

export default function Gallery({ manifest, ...options }: GalleryProps) {
  const data = usePluginData("@visualci-com/gallery-docusaurus") as GlobalData | undefined;
  const parsed = data?.manifests[manifest];
  if (!parsed) {
    throw new Error(`@visualci-com/gallery-docusaurus: add ${manifest} to the plugin's manifests in docusaurus.config`);
  }
  // Options are a fresh object each render: the HTML is the thing to compare.
  const html = render(buildModel(parsed, options));
  return useMemo(() => <GalleryMarkup html={html} />, [html]);
}
