// @visualci-com/gallery-vitepress/Screenshot: one screenshot, as a Vue component: the screen's <img>, or a <picture> that
// shows the dark shot to readers whose setting is dark. Its manifest must be one of the plugin's `manifests`, read
// when the site built; the other props are the library's screenshot options. It needs no script.
//
//   <Screenshot manifest="https://app.visualci.com/g/acme/web/gallery.json" screen="overview" link />
import { computed, defineComponent, h, type PropType } from "vue";
import { screenshot, type ScreenshotOptions } from "@visualci-com/gallery/render";
import data from "virtual:visualci-gallery";

export default defineComponent({
  name: "Screenshot",
  props: {
    /** The manifest's URL, as it appears in the plugin's `manifests`. */
    manifest: { type: String, required: true },
    screen: { type: String, required: true },
    group: String,
    theme: String,
    size: String,
    alt: String,
    link: Boolean,
    thumb: Boolean,
    loading: String as PropType<"lazy" | "eager">,
    dimensions: Array as PropType<ScreenshotOptions["dimensions"]>,
    groups: Object as PropType<ScreenshotOptions["groups"]>,
  },
  setup(props) {
    const html = computed(() => {
      const parsed = data.manifests[props.manifest];
      if (parsed === undefined)
        throw new Error(
          `@visualci-com/gallery-vitepress: add ${props.manifest} to the plugin's manifests in the Vite config`,
        );
      const { manifest: _, ...options } = props;
      try {
        return screenshot(parsed, options as ScreenshotOptions);
      } catch (e) {
        throw new Error(`The screenshot can't show ${props.manifest}: ${e instanceof Error ? e.message : String(e)}`);
      }
    });
    return () => h("span", { innerHTML: html.value });
  },
});
