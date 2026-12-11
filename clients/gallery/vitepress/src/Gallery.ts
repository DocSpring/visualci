// @visualci-com/gallery-vitepress/Gallery: the Vue component. Its manifest must be one of the plugin's `manifests`, read
// when the site built; every other attribute is a gallery option, passed through as it is (`heading-level` and
// `headingLevel` both work). VitePress renders it into each page's HTML, and @visualci-com/gallery's hydrate() brings it to
// life in the browser, again after each client-side navigation.
//
//   <Gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" :title="null" />
import { computed, defineComponent, h, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { hydrate, type Gallery as Hydrated } from "@visualci-com/gallery";
import { buildModel, render, type Options } from "@visualci-com/gallery/render";
import "@visualci-com/gallery/gallery.css";
import data from "virtual:visualci-gallery";

const camel = (key: string) => key.replace(/-([a-z0-9])/g, (_, c: string) => c.toUpperCase());

export default defineComponent({
  name: "Gallery",
  inheritAttrs: false,
  props: {
    /** The manifest's URL, as it appears in the plugin's `manifests`. */
    manifest: { type: String, required: true },
  },
  setup(props, { attrs }) {
    const html = computed(() => {
      const parsed = data.manifests[props.manifest];
      if (!parsed)
        throw new Error(
          `@visualci-com/gallery-vitepress: add ${props.manifest} to the plugin's manifests in the Vite config`,
        );
      const options = Object.fromEntries(Object.entries(attrs).map(([k, v]) => [camel(k), v])) as Options;
      return render(buildModel(parsed, options));
    });
    const el = ref<HTMLElement>();
    let gallery: Hydrated | undefined;
    const start = () => {
      gallery?.destroy();
      gallery = undefined;
      // The microtask after new options can run once the component is gone.
      if (el.value) gallery = hydrate(el.value);
    };
    onMounted(start);
    // New options render new HTML: the old gallery's listeners go, and the new markup is hydrated once it's in.
    watch(html, () => queueMicrotask(start), { flush: "post" });
    onBeforeUnmount(() => gallery?.destroy());
    // `vp-raw`: VitePress's router leaves the gallery's links alone. Its click listener runs first (on the window, in
    // the capture phase) and would load a tab's page itself, as /shots/web.html, beside the gallery's own pushState:
    // two history entries for one click, so Back stopped on the tab it had just left.
    return () => h("div", { ref: el, class: "vp-raw", innerHTML: html.value });
  },
});
