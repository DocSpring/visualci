import Layout from "@theme/Layout";
import Gallery from "@visualci-com/gallery-docusaurus/Gallery";

export default function Home() {
  return (
    <Layout title="Acme">
      <main className="container margin-vert--lg">
        <h1>Acme</h1>
        <Gallery
          manifest="https://app.visualci.com/g/acme/web/gallery.json"
          layout="strip"
          title={null}
          credit={false}
          seeAll={{ href: "/docs/screenshots" }}
        />
      </main>
    </Layout>
  );
}
