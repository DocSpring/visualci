import Link from "next/link";
import type { ReactNode } from "react";
import "@visualci-com/gallery/gallery.css";
import "./site.css";
import { ThemeToggle } from "./theme-toggle";

// The site's address: the canonical URLs of the gallery's pages (app/shots) are paths against it.
export const metadata = { metadataBase: new URL("https://acme.example") };

export default function Layout({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <body>
        <nav>
          <Link href="/">Home</Link> <Link href="/screenshots">Screenshots</Link> <Link href="/tour">Tour</Link>{" "}
          <Link href="/app">The app</Link> <ThemeToggle />
        </nav>
        {children}
      </body>
    </html>
  );
}
