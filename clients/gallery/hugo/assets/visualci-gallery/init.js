// Brings every gallery on the page to life once the page has loaded (the library's script runs just before this).
(function () {
  function start() {
    Array.prototype.forEach.call(document.querySelectorAll("[data-vg]"), function (el) {
      VisualCIGallery.hydrate(el);
    });
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();
