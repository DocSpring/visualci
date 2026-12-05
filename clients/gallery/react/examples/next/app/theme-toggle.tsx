"use client";
// The site's own toggle sets <html data-theme>, starting from the reader's setting. A gallery with themeSwitch={false}
// follows it.
export function ThemeToggle() {
  return (
    <button
      id="theme-toggle"
      type="button"
      onClick={() => {
        const html = document.documentElement;
        const dark = html.dataset.theme
          ? html.dataset.theme === "dark"
          : matchMedia("(prefers-color-scheme: dark)").matches;
        html.dataset.theme = dark ? "light" : "dark";
      }}
    >
      Light or dark
    </button>
  );
}
