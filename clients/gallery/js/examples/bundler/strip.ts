import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("home-screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  layout: "strip",
  title: null,
  credit: false,
  order: ["overview", "access"],
  seeAll: { href: "/screenshots/" },
});
