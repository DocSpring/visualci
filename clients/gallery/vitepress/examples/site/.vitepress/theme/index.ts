import DefaultTheme from "vitepress/theme";
import { enhanceApp } from "@visualci-com/gallery-vitepress/theme";
import "./custom.css";

// enhanceApp registers <Gallery> for every page's Markdown and lets galleries follow VitePress's dark mode.
export default { extends: DefaultTheme, enhanceApp };
