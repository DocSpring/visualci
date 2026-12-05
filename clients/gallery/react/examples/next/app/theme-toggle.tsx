"use client";
// The site's own toggle sets <html data-theme>. A gallery with themeSwitch={false} follows it.
export function ThemeToggle() {
  return (
    <button
      id="theme-toggle"
      type="button"
      onClick={() => {
        const html = document.documentElement;
        html.dataset.theme = html.dataset.theme === "dark" ? "light" : "dark";
      }}
    >
      Light or dark
    </button>
  );
}
