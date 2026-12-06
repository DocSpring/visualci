import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web/gallery.json",
  screens: {
    overview: { title: "Overview", caption: "Everything at a glance." },
  },
  order: ["overview"],
});
