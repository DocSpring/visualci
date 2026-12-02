import { useEffect, useRef, useState } from 'react'

/** VisualCI's own public gallery: its approved screenshots on main (visualci.yml's `gallery`), so the site's pictures
 * change when a change to them is approved, with no images in git. Always production's, on every build of the site. */
export const GALLERY = 'https://app.visualci.com/g/docspring/visualci'

export const galleryUrl = (name: string) => `${GALLERY}/${name}.png`

/** One gallery screenshot, sized up front so nothing moves while it loads. If it can't load (the app is down, the
 * screenshot was renamed), its description takes its place. */
export function GalleryImage({
  name,
  width,
  height,
  alt,
  className,
}: {
  name: string
  width: number
  height: number
  alt: string
  className?: string
}) {
  const ref = useRef<HTMLImageElement>(null)
  const [failed, setFailed] = useState(false)
  // An image that failed before the page hydrated fired its error event before React was listening.
  useEffect(() => {
    const img = ref.current
    if (img && img.complete && img.naturalWidth === 0) setFailed(true)
  }, [])
  if (failed) {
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
      width={width}
      height={height}
      alt={alt}
      loading="lazy"
      decoding="async"
      onError={() => setFailed(true)}
    />
  )
}
