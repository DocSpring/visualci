// @visualci-com/gallery-docusaurus/Screenshot: one screenshot, in MDX or a React page: the screen's <img>, or a <picture>
// that shows the dark shot to readers whose setting is dark. Its manifest must be one of the plugin's `manifests`,
// read when the site built; the props are the library's screenshot options. It needs no script.
//
//   import Screenshot from "@visualci-com/gallery-docusaurus/Screenshot";
//   <Screenshot manifest="https://app.visualci.com/g/acme/web/gallery.json" screen="overview" link />
import { usePluginData } from "@docusaurus/useGlobalData";
import { screenshot, type ScreenshotOptions } from "@visualci-com/gallery/render";
import type { GlobalData } from "./index.js";

export interface ScreenshotProps extends ScreenshotOptions {
  /** The manifest's URL, as it appears in the plugin's `manifests`. */
  manifest: string;
  className?: string;
}

function shown(manifest: string, run: () => string): string {
  try {
    return run();
  } catch (e) {
    throw new Error(`The screenshot can't show ${manifest}: ${e instanceof Error ? e.message : String(e)}`);
  }
}

export default function Screenshot({ manifest, className, ...options }: ScreenshotProps) {
  const data = usePluginData("@visualci-com/gallery-docusaurus") as GlobalData | undefined;
  const parsed = data?.manifests[manifest];
  if (parsed === undefined) {
    throw new Error(`@visualci-com/gallery-docusaurus: add ${manifest} to the plugin's manifests in docusaurus.config`);
  }
  return (
    <span
      className={className}
      dangerouslySetInnerHTML={{ __html: shown(manifest, () => screenshot(parsed, options)) }}
    />
  );
}
