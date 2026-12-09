/** Whether the app keeps its shell in the browser (public/sw.js, sc-11292). Off under automation (screenshot and
 * journey runs drive the app's reads themselves), unless a test turns it on with `vci-shell-worker`. */
export function shellWorkerWanted(nav: Navigator, storage: Pick<Storage, 'getItem'>, production: boolean): boolean {
  if (!('serviceWorker' in nav)) return false
  let forced = false
  try {
    forced = storage.getItem('vci-shell-worker') === 'on'
  } catch {
    // Storage refused: the default stands
  }
  return forced || (production && !nav.webdriver)
}

/** Register the shell's service worker once the page has loaded, where it's wanted. */
export function registerShellWorker() {
  if (!shellWorkerWanted(navigator, localStorage, import.meta.env.PROD)) return
  addEventListener('load', () => void navigator.serviceWorker.register('/sw.js').catch(() => {}))
}
