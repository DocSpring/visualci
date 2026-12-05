import { Gallery } from "visualci-gallery-react";

export const metadata = { title: "The app" };

export default function App() {
  return <Gallery manifest="https://app.visualci.com/g/acme/web.json" themeSwitch={false} />;
}
