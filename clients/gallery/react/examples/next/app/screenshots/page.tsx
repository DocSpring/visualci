import { Gallery } from "@visualci-com/gallery-react";

export const metadata = { title: "Screenshots" };

export default function Screenshots() {
  return (
    <Gallery
      manifest="https://app.visualci.com/g/acme/web/gallery.json"
      screens={{ overview: { title: "Overview", caption: "Everything at a glance." } }}
      order={["overview"]}
    />
  );
}
