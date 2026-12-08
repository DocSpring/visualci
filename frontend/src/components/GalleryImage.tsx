import { useEffect, useRef, useState } from 'react'
import { GALLERY } from '../../scripts/gallery-url.mjs'

/** VisualCI's own public gallery: its approved screenshots on main (visualci.yml's `gallery`), so the site's pictures
 * change when a change to them is approved, with no images in git. Always production's, on every build of the site:
 * a screenshot's URL there. */
export const galleryUrl = (name: string) => `${GALLERY}/${name}.png`

/** The 2x copy of a gallery screenshot (`…/1440-light-2x`), captured at device scale 2 for high-density screens. */
export const galleryUrl2x = (name: string) => `${GALLERY}/${name}-2x.png`

/** One gallery screenshot, sized up front so nothing moves while it loads. High-density screens get its 2x copy
 * (`srcset` by width, so a phone picks the 1x one). If the 2x copy can't load (not approved yet), the 1x one is used; if
 * neither can (the app is down, the screenshot was renamed), its description takes its place. */
export function GalleryImage({
  name,
  width,
  height,
  alt,
  sizes,
  className,
}: {
  name: string
  /** The 1x image's size in CSS pixels. */
  width: number
  height: number
  alt: string
  /** How wide the image shows, for picking 1x or 2x (`sizes`). */
  sizes: string
  className?: string
}) {
  const ref = useRef<HTMLImageElement>(null)
  const [stage, setStage] = useState<'srcset' | 'plain' | 'failed'>('srcset')
  // An image that failed before the page hydrated fired its error event before React was listening.
  useEffect(() => {
    const img = ref.current
    if (img && img.complete && img.naturalWidth === 0) setStage((s) => (s === 'srcset' ? 'plain' : 'failed'))
  }, [stage])
  if (stage === 'failed') {
    return (
      <span className={`gallery-missing ${className ?? ''}`} role="img" aria-label={alt}>
        {alt}
      </span>
    )
  }
  return (
    <img
      ref={ref}
      className={className}
      src={galleryUrl(name)}
      srcSet={stage === 'srcset' ? `${galleryUrl(name)} ${width}w, ${galleryUrl2x(name)} ${width * 2}w` : undefined}
      sizes={stage === 'srcset' ? sizes : undefined}
      width={width}
      height={height}
      alt={alt}
      loading="lazy"
      decoding="async"
      onError={() => setStage((s) => (s === 'srcset' ? 'plain' : 'failed'))}
    />
  )
}
