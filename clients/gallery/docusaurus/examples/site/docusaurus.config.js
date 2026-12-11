// The plugin reads each manifest when the site builds; the Gallery component renders one of them.
export default {
  title: "Acme",
  url: "https://acme.example",
  baseUrl: "/",
  onBrokenLinks: "throw",
  presets: [
    [
      "classic",
      {
        docs: { routeBasePath: "docs", sidebarPath: false },
        blog: false,
        theme: { customCss: "./src/css/custom.css" },
      },
    ],
  ],
  plugins: [
    [
      "@visualci-com/gallery-docusaurus",
      {
        manifests: ["https://app.visualci.com/g/acme/web/gallery.json"],
        // A page per group: /shots/web, /shots/iphone, …, and /shots itself showing the first.
        pages: [
          {
            path: "/shots",
            manifest: "https://app.visualci.com/g/acme/web/gallery.json",
            groups: {
              Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
              iPhone: {
                pageTitle: "Acme for iPhone: screenshots",
                description: "Acme's iPhone app, screen by screen.",
              },
            },
          },
        ],
      },
    ],
  ],
  themeConfig: {
    colorMode: { respectPrefersColorScheme: true },
    navbar: {
      title: "Acme",
      items: [
        { to: "/docs/screenshots", label: "Screenshots" },
        { to: "/docs/tour", label: "Tour" },
        { to: "/docs/app", label: "The app" },
      ],
    },
  },
};
