// A page per group of the gallery (path mode): /shots/web, /shots/iphone, …, and /shots itself showing the first. Each
// has its own title, description and canonical URL, and the tabs are links between them that the gallery's script
// follows in place.
import { Gallery, galleryMetadata, galleryParams } from "@visualci-com/gallery-react";

const gallery = {
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  tabPaths: "/shots",
  groups: {
    Web: { pageTitle: "Acme on the web: screenshots", description: "Every screen of Acme's web app." },
    iPhone: { pageTitle: "Acme for iPhone: screenshots", description: "Acme's iPhone app, screen by screen." },
  },
};
type Props = { params: Promise<{ group?: string[] }> };

export const dynamicParams = false;
export const generateStaticParams = () => galleryParams(gallery);
export const generateMetadata = async ({ params }: Props) => galleryMetadata(gallery, (await params).group?.[0]);

export default async function Shots({ params }: Props) {
  return <Gallery {...gallery} group={(await params).group?.[0]} />;
}
