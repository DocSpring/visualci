import { type ReactNode, useEffect, useRef, useState } from 'react'
import { galleryUrl, galleryUrl2x } from './GalleryImage'

/** A gallery screenshot on the page (its thumbnail, `children`, with a zoom-in cursor) that opens full size in a native
 * <dialog>: Escape, the close button, a click on the image (zoom-out cursor) or on the backdrop closes it, and focus goes back to the thumbnail. The full-size copy is the
 * light or dark one, matching the page (`.lp-shot-light`/`.lp-shot-dark`), at 2x on high-density screens, and is only
 * fetched once opened. Without JavaScript the thumbnail is a link to the light image. */
export function GalleryZoom({
  light,
  dark,
  title,
  alt,
  children,
}: {
  /** The gallery names of the light and dark screenshots. */
  light: string
  dark: string
  /** The dialog's heading. */
  title: string
  alt: string
  children: ReactNode
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const opener = useRef<HTMLAnchorElement>(null)
  const [open, setOpen] = useState(false)

  // The page behind the dialog doesn't scroll. A page with a scrollbar keeps its gutter, so it doesn't shift sideways.
  useEffect(() => {
    if (!open) return
    const html = document.documentElement
    const before = [html.style.overflow, html.style.getPropertyValue('scrollbar-gutter')]
    if (html.scrollHeight > html.clientHeight) html.style.setProperty('scrollbar-gutter', 'stable')
    html.style.overflow = 'hidden'
    return () => {
      html.style.overflow = before[0]
      if (before[1]) html.style.setProperty('scrollbar-gutter', before[1])
      else html.style.removeProperty('scrollbar-gutter')
    }
  }, [open])

  useEffect(() => {
    const box = dialog.current
    if (open && box && !box.open) box.showModal()
  }, [open])

  const close = () => dialog.current?.close()
  const big = (name: string, className: string) => (
    <img
      className={className}
      src={galleryUrl(name)}
      srcSet={`${galleryUrl(name)} 1x, ${galleryUrl2x(name)} 2x`}
      alt={alt}
      decoding="async"
      // Clicking the full-size image closes it too (its cursor is zoom-out).
      onClick={close}
      // A 2x copy that can't load: the 1x one.
      onError={(e) => e.currentTarget.removeAttribute('srcset')}
    />
  )

  return (
    <>
      <a
        ref={opener}
        className="lp-zoom"
        href={galleryUrl(light)}
        aria-haspopup="dialog"
        aria-label={`${title}: view full size`}
        onClick={(e) => {
          if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
          if (typeof HTMLDialogElement === 'undefined') return
          e.preventDefault()
          setOpen(true)
        }}
      >
        {children}
      </a>
      <dialog
        ref={dialog}
        className="lp-zoom-box"
        aria-labelledby="lp-zoom-title"
        onClick={(e) => {
          if (e.target === dialog.current) close() // the dimmed backdrop, outside the dialog's box
        }}
        onClose={() => {
          setOpen(false)
          opener.current?.focus()
        }}
      >
        <div className="lp-zoom-bar">
          <h2 id="lp-zoom-title">{title}</h2>
          <button type="button" className="lp-zoom-close" onClick={close} aria-label="Close">
            <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
              <path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
            </svg>
          </button>
        </div>
        <div className="lp-zoom-view">
          {open && (
            <>
              {big(light, 'lp-shot-light')}
              {big(dark, 'lp-shot-dark')}
            </>
          )}
        </div>
      </dialog>
    </>
  )
}
