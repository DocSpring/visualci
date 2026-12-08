import { createContext, useContext, type MouseEvent } from 'react'

/** How big a snapshot's images are shown: fitted to the screen (never larger than their own size), at their own size,
 *  or at twice it. One zoom for the whole page, so both sides and the diff stay the same size. */
export const ZOOMS = ['fit', '100', '200'] as const
export type Zoom = (typeof ZOOMS)[number]
export const zoomLabel: Record<Zoom, string> = { fit: 'Fit', '100': '100%', '200': '200%' }

export const ZoomContext = createContext<{ zoom: Zoom; setZoom: (z: Zoom) => void }>({ zoom: 'fit', setZoom: () => {} })

/** The device scale a screenshot was taken at, from its name (`dashboard/390-light-2x`, `home@3x.png`), else 1. A
 *  capture at scale 2 has two image pixels for each pixel of the screen it shows. */
export function captureScale(name: string): number {
  const m = /[-@_](\d(?:\.\d+)?)x$/i.exec(name.replace(/\.(png|jpe?g|webp)$/i, ''))
  const scale = m ? Number(m[1]) : 1
  return scale >= 1 && scale <= 4 ? scale : 1
}

/** The narrowest a fitted image gets (or its own width, if less): a tall phone screenshot fitted to the screen's
 *  height would otherwise be too narrow to read. */
const FIT_FLOOR = 360

/**
 * The width to show an image of `size` image pixels at, as a CSS length. Never more than its own size: its pixels
 * divided by its capture scale, so a 390-wide phone screenshot is shown 390 wide. `fit` also keeps it within the
 * screen's height (`--fit-h`), down to FIT_FLOOR; `100` and `200` are one and two times its own size.
 */
export function shotWidth(size: [number, number], scale: number, zoom: Zoom): string {
  const own = size[0] / scale
  if (zoom === '100') return `${round(own)}px`
  if (zoom === '200') return `${round(own * 2)}px`
  const aspect = size[1] > 0 ? size[0] / size[1] : 1
  return `min(${round(own)}px, max(calc(var(--fit-h) * ${aspect.toFixed(4)}), ${round(Math.min(own, FIT_FLOOR))}px))`
}

/** An image's width when it shares a canvas with another of a different size (a page that changed size): its share of
 *  the canvas's width, so both show at one scale, as the slider and the diff show them. Fit to the same height, a
 *  taller page would show smaller. */
export function shotWidthOn(size: [number, number], canvas: [number, number] | undefined, scale: number, zoom: Zoom): string {
  if (!canvas || zoom !== 'fit' || (size[0] === canvas[0] && size[1] === canvas[1])) return shotWidth(size, scale, zoom)
  return `calc(${shotWidth(canvas, scale, zoom)} * ${(size[0] / canvas[0]).toFixed(4)})`
}

const round = (n: number) => Math.round(n * 100) / 100

/** The zoom a click on an image moves to: from Fit to 100% (or 200% when the image already shows at its own size),
 *  and back to Fit from either. */
export function nextZoom(zoom: Zoom, shownWidth: number, ownWidth: number): Zoom {
  if (zoom !== 'fit') return 'fit'
  return shownWidth < ownWidth - 1 ? '100' : '200'
}

/**
 * Click-to-zoom on an image (`.shot` with `data-own-width`): changes the page's zoom, then scrolls so the point that
 * was clicked stays under the pointer. Ignored while a comment pin is being placed, and on links and buttons.
 */
export function useZoomClick() {
  const { zoom, setZoom } = useContext(ZoomContext)
  return (e: MouseEvent<HTMLElement>) => {
    const shot = e.currentTarget
    const target = e.target as HTMLElement
    if (shot.querySelector('[data-placing]') || target.closest('a, button, [data-pin]')) return
    const own = Number(shot.dataset.ownWidth)
    if (!own) return
    const before = shot.getBoundingClientRect()
    const fx = (e.clientX - before.left) / before.width
    const fy = (e.clientY - before.top) / before.height
    const { clientX, clientY } = e
    setZoom(nextZoom(zoom, before.width, own))
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        const after = shot.getBoundingClientRect()
        const scroller = shot.parentElement
        if (scroller) scroller.scrollLeft += after.left + fx * after.width - clientX
        window.scrollBy(0, after.top + fy * after.height - clientY)
      }),
    )
  }
}
