// The site's own toggle sets <html data-theme>, starting from the reader's setting. A gallery with themeSwitch=false
// follows it.
document.addEventListener("click", function (event) {
  if (!event.target.closest("#theme-toggle")) return;
  var html = document.documentElement;
  var dark = html.dataset.theme ? html.dataset.theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
  html.dataset.theme = dark ? "light" : "dark";
});
