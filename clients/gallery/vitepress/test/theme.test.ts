// @vitest-environment jsdom
// enhanceApp registers <Gallery> and <Screenshot>, and <html data-theme> follows VitePress's `dark` class from then on.
import { describe, expect, it, vi } from "vitest";
import { enhanceApp } from "../src/theme.js";
import Gallery from "../src/Gallery.js";
import Screenshot from "../src/Screenshot.js";

describe("@visualci-com/gallery-vitepress/theme", () => {
  it("registers the component and mirrors the dark class to data-theme", async () => {
    const html = document.documentElement;
    html.classList.add("dark");
    const component = vi.fn();
    enhanceApp({ app: { component } as never });
    expect(component).toHaveBeenCalledWith("Gallery", Gallery);
    expect(component).toHaveBeenCalledWith("Screenshot", Screenshot);
    expect(html.dataset.theme).toBe("dark");
    html.classList.remove("dark");
    await vi.waitFor(() => expect(html.dataset.theme).toBe("light"));
    html.classList.add("dark");
    await vi.waitFor(() => expect(html.dataset.theme).toBe("dark"));
  });
});
