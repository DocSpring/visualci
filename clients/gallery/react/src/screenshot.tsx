// One screenshot, as an async server component: it reads the manifest and renders the screen's <img>, or a <picture>
// that shows the dark shot to readers whose setting is dark. It needs no script or stylesheet. A manifest that can't
// be read, or a screen with no shot for what's asked, throws, so a static build fails.
import { loadManifest, screenshot, type ManifestSource, type ScreenshotOptions } from "visualci-gallery/render";

/** The screenshot's options (screen, group, theme, size, alt, link, thumb, loading, dimensions, groups) and how to
 * read the manifest (manifest, timeout, attempts, fetch). */
export type ScreenshotProps = ScreenshotOptions & ManifestSource & { className?: string };

export async function Screenshot({ manifest, timeout, attempts, fetch, className, ...options }: ScreenshotProps) {
  const html = screenshot(await loadManifest({ manifest, timeout, attempts, fetch }), options);
  return <span className={className} dangerouslySetInnerHTML={{ __html: html }} />;
}
