// The combobox of a dimension's values (WAI-ARIA APG select-only): a button that opens a listbox. Enter, Space or Down
// open it on the current value, Up and Home on the first, End on the last; in the list, Up, Down, Home, End and typed
// letters move the active option, Enter or Space choose it, Escape closes and Tab chooses and moves on.
import { toArray } from "./browser.js";

export function combos(set: (key: string, value: string) => void) {
  let openCombo: HTMLElement | null = null;
  let typed = "";
  let typedAt = 0;
  const listOf2 = (button: Element) => button.parentElement!.querySelector<HTMLElement>(".vg-combo-list")!;
  const optionsOf = (button: Element) =>
    toArray(listOf2(button).querySelectorAll<HTMLElement>('[role="option"]')).filter((o) => !o.hidden);
  function activate(button: HTMLElement, option: HTMLElement | undefined) {
    if (!option) return;
    for (const o of optionsOf(button)) o.classList.toggle("vg-active", o === option);
    button.setAttribute("aria-activedescendant", option.id);
    option.scrollIntoView?.({ block: "nearest" });
  }
  const activeOf = (button: Element) => optionsOf(button).find((o) => o.classList.contains("vg-active"));
  function openList(button: HTMLElement, at: "chosen" | "first" | "last" = "chosen") {
    closeCombo();
    const list = listOf2(button);
    list.hidden = false;
    button.setAttribute("aria-expanded", "true");
    openCombo = button;
    const opts = optionsOf(button);
    const chosenOpt = opts.find((o) => o.getAttribute("aria-selected") === "true");
    activate(button, at === "first" ? opts[0] : at === "last" ? opts[opts.length - 1] : (chosenOpt ?? opts[0]));
  }
  function closeCombo() {
    if (!openCombo) return;
    listOf2(openCombo).hidden = true;
    openCombo.setAttribute("aria-expanded", "false");
    openCombo.removeAttribute("aria-activedescendant");
    openCombo = null;
  }
  function toggleCombo(button: HTMLElement) {
    if (openCombo === button) closeCombo();
    else openList(button);
  }
  function choose(option: HTMLElement) {
    const dim = option.closest("[data-vg-dim]")?.getAttribute("data-vg-dim");
    const value = option.getAttribute("data-vg-set");
    const button = option.closest(".vg-combo")?.querySelector<HTMLElement>(".vg-combo-button");
    closeCombo();
    if (dim && value) set(dim, value);
    button?.focus();
  }
  function comboKey(e: KeyboardEvent, button: HTMLElement): boolean {
    const isOpen = openCombo === button;
    const opts = optionsOf(button);
    const active = activeOf(button);
    const i = active ? opts.indexOf(active) : -1;
    if (!isOpen) {
      if (e.key === "Enter" || e.key === " " || e.key === "ArrowDown") openList(button);
      else if (e.key === "ArrowUp") openList(button, "first");
      else if (e.key === "Home") openList(button, "first");
      else if (e.key === "End") openList(button, "last");
      else return false;
      return true;
    }
    if (e.key === "ArrowDown") activate(button, opts[Math.min(i + 1, opts.length - 1)]);
    else if (e.key === "ArrowUp") activate(button, opts[Math.max(i - 1, 0)]);
    else if (e.key === "Home") activate(button, opts[0]);
    else if (e.key === "End") activate(button, opts[opts.length - 1]);
    else if (e.key === "Enter" || e.key === " ") {
      if (active) choose(active);
    } else if (e.key === "Escape") closeCombo();
    else if (e.key === "Tab") {
      if (active) {
        const dim = active.closest("[data-vg-dim]")?.getAttribute("data-vg-dim");
        const value = active.getAttribute("data-vg-set");
        closeCombo();
        if (dim && value) set(dim, value);
      }
      return false;
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      // Typing goes to the next option whose label starts with what was typed (within half a second).
      const now = Date.now();
      typed = now - typedAt > 500 ? e.key.toLowerCase() : typed + e.key.toLowerCase();
      typedAt = now;
      const from = typed.length === 1 ? i + 1 : Math.max(i, 0);
      const order = opts.slice(from).concat(opts.slice(0, from));
      activate(
        button,
        order.find((o) => (o.textContent ?? "").toLowerCase().startsWith(typed)),
      );
    } else return false;
    return true;
  }
  // A <button> clicks on Space's keyup in some browsers, which would toggle the list straight back.
  const onKeyUp = (e: KeyboardEvent) => {
    if (e.key === " " && (e.target as HTMLElement).classList?.contains("vg-combo-button")) e.preventDefault();
  };
  const onOutside = (e: Event) => {
    if (openCombo && !openCombo.parentElement!.contains(e.target as Node)) closeCombo();
  };
  return { toggleCombo, closeCombo, choose, comboKey, onKeyUp, onOutside };
}
