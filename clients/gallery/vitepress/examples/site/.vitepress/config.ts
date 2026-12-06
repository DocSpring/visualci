import { defineConfig } from "vitepress";
import { visualciGallery } from "visualci-gallery-vitepress";

// The plugin reads each manifest when the site builds; the Gallery component renders one of them.
export default defineConfig({
  title: "Acme",
  outDir: process.env.VITEPRESS_OUT_DIR || ".vitepress/dist",
  themeConfig: {
    nav: [
      { text: "Screenshots", link: "/screenshots" },
      { text: "Tour", link: "/tour" },
      { text: "The app", link: "/app" },
    ],
  },
  vite: {
    plugins: [visualciGallery({ manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] })],
  },
});
