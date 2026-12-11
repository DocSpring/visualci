// @visualci-com/gallery-vitepress/theme: for the site's .vitepress/theme/index.ts. enhanceApp() registers <Gallery> and
// <Screenshot> for every page's Markdown and, in the browser, keeps <html data-theme> in step with VitePress's dark
// mode (it marks dark with <html class="dark">), so a gallery with themeSwitch false follows the site's toggle.
//
//   import DefaultTheme from "vitepress/theme";
//   import { enhanceApp } from "@visualci-com/gallery-vitepress/theme";
//   export default { extends: DefaultTheme, enhanceApp };
import type { App } from "vue";
import Gallery from "./Gallery.js";
import Screenshot from "./Screenshot.js";

let following = false;

/** Mirrors VitePress's `dark` class on <html> to `data-theme`, which the gallery reads, now and on every change. */
export function followDarkClass(): void {
  if (following || typeof document === "undefined") return;
  following = true;
  const html = document.documentElement;
  const sync = () => {
    const theme = html.classList.contains("dark") ? "dark" : "light";
    if (html.getAttribute("data-theme") !== theme) html.setAttribute("data-theme", theme);
  };
  sync();
  new MutationObserver(sync).observe(html, { attributes: true, attributeFilter: ["class"] });
}

export function enhanceApp({ app }: { app: App }): void {
  app.component("Gallery", Gallery);
  app.component("Screenshot", Screenshot);
  followDarkClass();
}
