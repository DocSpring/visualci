import { Screenshot } from "@visualci-com/gallery-react";

export const metadata = { title: "Overview" };

export default function Overview() {
  return (
    <>
      <h1>Overview</h1>
      {/* One screenshot, in the reader's light or dark mode, linked to the full-size original. */}
      <Screenshot manifest="https://app.visualci.com/g/acme/web/gallery.json" screen="overview" link />
    </>
  );
}
