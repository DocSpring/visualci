/** /screenshots/ in the browser. The prerendered page is a grid of screens, each showing its desktop light version
 * and linking to it, which works without JavaScript. This adds the bar that switches every card between light and
 * dark and desktop and phone, and a lightbox with the same switches, previous and next. A screenshot that can't load
 * shows its name instead. */

type Theme = 'light' | 'dark'
type Device = 'desktop' | 'phone'
type Version = { device: Device; theme: Theme; url: string; url2x?: string; width: number; height: number }

const versionsOf = (card: HTMLElement) => JSON.parse(card.dataset.versions ?? '[]') as Version[]

/** The version for a theme and device: exactly that, else the same device, else the same theme, else any. */
function pick(versions: Version[], device: Device, theme: Theme): Version {
  return (
    versions.find((v) => v.device === device && v.theme === theme) ??
    versions.find((v) => v.device === device) ??
    versions.find((v) => v.theme === theme) ??
    versions[0]
  )
}

function siteTheme(): Theme {
  const set = document.documentElement.dataset.theme
  if (set === 'light' || set === 'dark') return set
  return matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
}

/** A segmented control: a radio group of buttons. */
function seg<T extends string>(label: string, options: [T, string][], value: () => T, set: (v: T) => void) {
  const el = document.createElement('div')
  el.className = 'seg seg-sm'
  el.setAttribute('role', 'radiogroup')
  el.setAttribute('aria-label', label)
  for (const [v, text] of options) {
    const b = document.createElement('button')
    b.type = 'button'
    b.className = 'seg-btn'
    b.setAttribute('role', 'radio')
    b.dataset.value = v
    b.textContent = text
    b.addEventListener('click', () => set(v))
    el.append(b)
  }
  const sync = () => el.querySelectorAll<HTMLButtonElement>('button').forEach((b) => b.setAttribute('aria-checked', String(b.dataset.value === value())))
  return { el, sync }
}

function missing(img: HTMLImageElement) {
  const span = document.createElement('span')
  span.className = 'gallery-missing'
  span.textContent = img.alt
  img.replaceWith(span)
}

function watch(img: HTMLImageElement) {
  if (img.complete && img.naturalWidth === 0 && img.getAttribute('src')) missing(img)
  else img.addEventListener('error', () => missing(img), { once: true })
}

export function enhanceScreenshots(root: HTMLElement) {
  const state: { theme: Theme; device: Device } = { theme: siteTheme(), device: 'desktop' }
  const cards = [...root.querySelectorAll<HTMLAnchorElement>('.gx-card')]
  const bar = document.createElement('div')
  bar.className = 'gx-bar'
  const themes = seg<Theme>('Theme', [['light', 'Light'], ['dark', 'Dark']], () => state.theme, (t) => { state.theme = t; apply() })
  const devices = seg<Device>('Device', [['desktop', 'Desktop'], ['phone', 'Phone']], () => state.device, (d) => { state.device = d; apply() })
  bar.append(themes.el, devices.el)
  root.prepend(bar)

  function apply() {
    themes.sync()
    devices.sync()
    for (const grid of root.querySelectorAll<HTMLElement>('.gx-grid')) grid.dataset.device = state.device
    for (const card of cards) {
      const v = pick(versionsOf(card), state.device, state.theme)
      const thumb = card.querySelector<HTMLElement>('.gx-thumb')!
      thumb.dataset.device = v.device
      let img = thumb.querySelector('img')
      if (!img) {
        thumb.replaceChildren((img = document.createElement('img')))
        img.alt = card.dataset.title ?? ''
        img.loading = 'lazy'
        img.decoding = 'async'
      }
      if (img.getAttribute('src') !== v.url) {
        img.width = v.width
        img.height = v.height
        img.src = v.url
        watch(img)
      }
      card.href = v.url
    }
    if (dialog.open) show(current)
  }

  // The lightbox: one screen at a time, its whole image at its own ratio, the same switches, previous and next.
  const dialog = document.createElement('dialog')
  dialog.className = 'gx-lightbox'
  dialog.innerHTML =
    '<div class="gx-lb-bar"><strong class="gx-lb-title"></strong><span class="gx-lb-segs"></span>' +
    '<span class="gx-lb-nav"><button type="button" class="btn btn-secondary btn-sm" data-go="-1" aria-label="Previous screen">‹</button>' +
    '<button type="button" class="btn btn-secondary btn-sm" data-go="1" aria-label="Next screen">›</button>' +
    '<button type="button" class="btn btn-secondary btn-sm" data-close aria-label="Close">Close</button></span></div>' +
    '<div class="gx-lb-view"></div>'
  const lbThemes = seg<Theme>('Theme', [['light', 'Light'], ['dark', 'Dark']], () => state.theme, (t) => { state.theme = t; apply() })
  const lbDevices = seg<Device>('Device', [['desktop', 'Desktop'], ['phone', 'Phone']], () => state.device, (d) => { state.device = d; apply() })
  dialog.querySelector('.gx-lb-segs')!.append(lbThemes.el, lbDevices.el)
  document.body.append(dialog)
  let current = 0

  function show(i: number) {
    current = (i + cards.length) % cards.length
    const card = cards[current]
    const v = pick(versionsOf(card), state.device, state.theme)
    lbThemes.sync()
    lbDevices.sync()
    dialog.querySelector('.gx-lb-title')!.textContent = card.dataset.title ?? ''
    const view = dialog.querySelector<HTMLElement>('.gx-lb-view')!
    view.dataset.device = v.device
    // A new image element for every screen and version: reusing one keeps showing the previous picture until the new
    // one has loaded (with srcset, browsers keep the old candidate on screen), so a click could show the screen opened
    // before. Until it loads, the card's thumbnail (already loaded) stands in, blurred, in a frame of the right shape.
    const frame = document.createElement('span')
    frame.className = 'gx-lb-frame'
    frame.style.aspectRatio = `${v.width} / ${v.height}`
    frame.dataset.loading = 'true'
    const thumb = card.querySelector<HTMLImageElement>('.gx-thumb img')
    if (thumb?.currentSrc) {
      const placeholder = document.createElement('img')
      placeholder.className = 'gx-lb-placeholder'
      placeholder.alt = ''
      placeholder.setAttribute('aria-hidden', 'true')
      placeholder.src = thumb.currentSrc
      frame.append(placeholder)
    }
    const img = document.createElement('img')
    img.className = 'gx-lb-image'
    img.decoding = 'async'
    img.alt = `${card.dataset.title ?? ''}, ${v.device}, ${v.theme}`
    img.width = v.width
    img.height = v.height
    // The 2x copy on high-density screens, chosen by width so a phone takes the 1x one.
    if (v.url2x) {
      img.srcset = `${v.url} ${v.width}w, ${v.url2x} ${v.width * 2}w`
      img.sizes = v.device === 'phone' ? `min(${v.width}px, 100vw)` : 'min(1280px, 100vw)'
    }
    img.addEventListener('load', () => delete frame.dataset.loading)
    // A 2x copy that isn't published yet: fall back to the 1x one.
    img.addEventListener('error', () => {
      if (img.srcset) img.removeAttribute('srcset')
      else delete frame.dataset.loading
    })
    img.src = v.url
    frame.append(img)
    view.replaceChildren(frame)
    view.scrollTop = 0
    if (!dialog.open) dialog.showModal()
  }

  root.addEventListener('click', (e) => {
    const card = (e.target as Element).closest<HTMLAnchorElement>('.gx-card')
    if (!card || e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return
    e.preventDefault()
    show(cards.indexOf(card))
  })
  dialog.addEventListener('click', (e) => {
    const t = e.target as HTMLElement
    if (t === dialog || t.closest('[data-close]')) dialog.close()
    const go = t.closest<HTMLElement>('[data-go]')
    if (go) show(current + Number(go.dataset.go))
  })
  dialog.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowRight') show(current + 1)
    else if (e.key === 'ArrowLeft') show(current - 1)
  })
  for (const img of root.querySelectorAll<HTMLImageElement>('.gx-thumb img')) watch(img)
  apply()
}
