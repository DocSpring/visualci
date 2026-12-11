import { mount } from "@visualci-com/gallery";
import "@visualci-com/gallery/gallery.css";

mount(document.getElementById("home-screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  layout: "strip",
  title: null,
  credit: false,
  order: ["overview", "access"],
  seeAll: { href: "/screenshots/" },
});
