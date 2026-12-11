import { mount } from "@visualci-com/gallery";
import "@visualci-com/gallery/gallery.css";

mount(document.getElementById("screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  themeSwitch: false,
});

// The site's own toggle sets <html data-theme>, and the gallery follows it.
document.getElementById("theme-toggle")!.addEventListener("click", () => {
  const html = document.documentElement;
  html.dataset.theme = html.dataset.theme === "dark" ? "light" : "dark";
});
