// The server half: an async server component that reads the manifest and renders the gallery's HTML on the server
// (Next.js app router: when the page builds, or on each request for a dynamic page). A manifest that can't be read, or
// has nothing to show, throws, so a static build fails rather than ship an empty page.
import { load, render, type LoadOptions } from "@visualci-com/gallery/render";
import { GalleryMarkup } from "./gallery-markup.js";

/** The gallery's options and load()'s (manifest, timeout, attempts, fetch), passed through as they are. */
export type GalleryProps = LoadOptions;

export async function Gallery(props: GalleryProps) {
  return <GalleryMarkup html={render(await load(props))} />;
}
