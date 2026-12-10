// The framework examples' page per group (path mode, /shots/web, /shots/iphone and /shots), shared by the Docusaurus,
// VitePress and React example tests: the gallery options each example passes, and what a built page's head says.

/** The options the examples' /shots pages give the gallery, but for `group`. */
export const SHOTS = {
  tabPaths: "/shots",
  groups: {
    Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
    iPhone: { pageTitle: "Acme for iPhone: screenshots", description: "Acme's iPhone app, screen by screen." },
  },
};

/** A built page's title, meta description (as written, entities and all) and canonical URLs. */
export function head(html: string) {
  return {
    title: /<title[^>]*>([^<]*)<\/title>/.exec(html)?.[1],
    description: /<meta[^>]*name="description"[^>]*content="([^"]*)"/.exec(html)?.[1] ?? null,
    canonical: [...html.matchAll(/<link[^>]*rel="canonical"[^>]*href="([^"]*)"/g)].map((m) => m[1]),
  };
}
