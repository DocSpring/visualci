/** /screenshots/ in the browser: the prerendered groups become tabs, a screenshot opens in a lightbox with all its
 * versions (light and dark, wide and narrow), and one that can't load shows its name instead. Without JavaScript the
 * page is the same list, each card a link to the image. */

type Variant = { url: string; label: string; width: number; height: number }

export function enhanceScreenshots(root: HTMLElement) {
  const groups = [...root.querySelectorAll<HTMLElement>('.shots-group')]
  for (const img of root.querySelectorAll<HTMLImageElement>('.shots-card img')) {
    const broken = () => {
      const span = document.createElement('span')
      span.className = 'gallery-missing'
      span.textContent = img.alt
      img.closest('picture')?.replaceWith(span)
    }
    if (img.complete && img.naturalWidth === 0) broken()
    else img.addEventListener('error', broken, { once: true })
  }

  // Tabs: one group at a time, kept in the URL's hash.
  if (groups.length > 1) {
    const tabs = document.createElement('div')
    tabs.className = 'seg shots-tabs'
    tabs.setAttribute('role', 'tablist')
    tabs.setAttribute('aria-label', 'Screenshot groups')
    const select = (id: string, push: boolean) => {
      const target = groups.find((g) => g.id === id) ?? groups[0]
      for (const g of groups) g.hidden = g !== target
      for (const b of tabs.querySelectorAll<HTMLButtonElement>('button')) b.setAttribute('aria-selected', String(b.dataset.id === target.id))
      if (push) history.replaceState(null, '', `#${target.id}`)
    }
    for (const g of groups) {
      const b = document.createElement('button')
      b.type = 'button'
      b.className = 'seg-btn'
      b.setAttribute('role', 'tab')
      b.dataset.id = g.id
      b.textContent = `${g.dataset.name ?? g.id} (${g.querySelectorAll('.shots-card').length})`
      b.addEventListener('click', () => select(g.id, true))
      tabs.append(b)
      g.querySelector('h2')?.classList.add('sr-only')
    }
    root.prepend(tabs)
    select(location.hash.slice(1), false)
  }

  // The lightbox: every version of one screenshot; arrow keys move through the group.
  const dialog = document.createElement('dialog')
  dialog.className = 'shots-lightbox'
  dialog.setAttribute('aria-label', 'Screenshot')
  document.body.append(dialog)
  const open = (card: HTMLAnchorElement) => {
    const variants = JSON.parse(card.dataset.variants ?? '[]') as Variant[]
    const title = card.querySelector('.shots-caption .mono')?.textContent ?? ''
    dialog.replaceChildren()
    const head = document.createElement('div')
    head.className = 'shots-lightbox-head'
    const h = document.createElement('strong')
    h.className = 'mono'
    h.textContent = title
    const close = document.createElement('button')
    close.type = 'button'
    close.className = 'btn btn-secondary btn-sm'
    close.textContent = 'Close'
    close.addEventListener('click', () => dialog.close())
    head.append(h, close)
    const list = document.createElement('div')
    list.className = 'shots-lightbox-list'
    for (const v of variants) {
      const fig = document.createElement('figure')
      const img = document.createElement('img')
      img.src = v.url
      img.width = v.width
      img.height = v.height
      img.alt = `${title}, ${v.label}`
      img.decoding = 'async'
      const cap = document.createElement('figcaption')
      const link = document.createElement('a')
      link.href = v.url
      link.textContent = v.label
      cap.append(link)
      fig.append(cap, img)
      list.append(fig)
    }
    dialog.append(head, list)
    dialog.dataset.index = card.dataset.index
    if (!dialog.open) dialog.showModal()
    list.scrollTop = 0
  }
  const cards = () => [...root.querySelectorAll<HTMLAnchorElement>('.shots-group:not([hidden]) .shots-card a')]
  root.addEventListener('click', (e) => {
    const card = (e.target as Element).closest<HTMLAnchorElement>('.shots-card a')
    if (!card || e.metaKey || e.ctrlKey || e.shiftKey) return
    e.preventDefault()
    cards().forEach((c, i) => (c.dataset.index = String(i)))
    open(card)
  })
  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close()
  })
  dialog.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
    const list = cards()
    const i = Number(dialog.dataset.index ?? 0) + (e.key === 'ArrowRight' ? 1 : -1)
    if (list[i]) {
      list.forEach((c, n) => (c.dataset.index = String(n)))
      open(list[i])
    }
  })
}
