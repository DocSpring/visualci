// @visualci-com/gallery-react: `import { Gallery, Screenshot } from "@visualci-com/gallery-react"` in a server component
// (Next.js app router), or `import { GalleryMarkup } from "@visualci-com/gallery-react/client"` with HTML rendered elsewhere (a loader,
// getStaticProps, a build script). The stylesheet is the library's: `import "@visualci-com/gallery/gallery.css"`.
export { Gallery, type GalleryProps } from "./gallery.js";
export { GalleryMarkup, type GalleryMarkupProps } from "./gallery-markup.js";
export { Screenshot, type ScreenshotProps } from "./screenshot.js";
export { galleryParams, galleryMetadata, type GalleryPagesOptions } from "./pages.js";
