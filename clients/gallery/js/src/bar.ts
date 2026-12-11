/** Stops a press on the full-size view's bar buttons from selecting text: a quick second click on ‹ or › is a double
 * click, which selects the picture and then the title (the title itself stays selectable). A disabled › gets no mouse
 * events (gallery-view.css lets the press through to its .vg-controls), so their area counts too. Returns the
 * function that removes it. */
export function holdSelection(bar: HTMLElement): () => void {
  const press = (e: MouseEvent) => {
    if ((e.target as Element).closest?.("button, .vg-controls")) e.preventDefault();
  };
  bar.addEventListener("mousedown", press);
  return () => bar.removeEventListener("mousedown", press);
}
