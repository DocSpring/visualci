import { Gallery } from "@visualci-com/gallery-react";

export const metadata = { title: "Tour" };

export default function Tour() {
  return (
    <Gallery
      manifest="https://app.visualci.com/g/acme/web/gallery.json"
      title="See it in action"
      headingLevel={2}
      screens={{
        overview: { title: "Overview", caption: "What needs you, at a glance." },
        "ios/sessions": { title: "Sessions", caption: "Every session on every machine." },
      }}
      order={["overview", "access"]}
      groups={{ "Mac approver": { title: "On the Mac", fit: "contain" } }}
      groupOrder={["iPhone", "Web"]}
    />
  );
}
