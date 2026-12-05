import type { ReactNode } from "react";
import "visualci-gallery/gallery.css";
import "./site.css";
import { ThemeToggle } from "./theme-toggle";

export default function Layout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" data-theme="light">
      <body>
        <ThemeToggle />
        {children}
      </body>
    </html>
  );
}
