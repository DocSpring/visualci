import { Gallery } from "@visualci-com/gallery-react";

export default function Home() {
  return (
    <main>
      <h1>Acme</h1>
      <Gallery
        manifest="https://app.visualci.com/g/acme/web/gallery.json"
        layout="strip"
        title={null}
        credit={false}
        seeAll={{ href: "/screenshots" }}
      />
    </main>
  );
}
