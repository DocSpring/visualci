import { galleryPaths } from "@visualci-com/gallery-vitepress";

export default {
  paths: () =>
    galleryPaths({
      manifest: "https://app.visualci.com/g/acme/web/gallery.json",
      tabPaths: "/shots",
      groups: {
        Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
        iPhone: { pageTitle: "Acme for iPhone: screenshots", description: "Acme's iPhone app, screen by screen." },
      },
    }),
};
