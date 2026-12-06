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
  plugins: [["visualci-gallery-docusaurus", { manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] }]],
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
