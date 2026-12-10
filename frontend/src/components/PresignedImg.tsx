import { useCallback, useRef, useState, type ImgHTMLAttributes } from 'react'

import { LOCAL } from '../lib/local'

/**
 * Presigned blob URLs expire after an hour. When one fails to load (403), ask the owner query for fresh URLs, at
 * most once every 20 seconds per query.
 */
export function useExpiredRefetch(refetch: () => unknown) {
  const last = useRef(0)
  return useCallback(() => {
    const now = Date.now()
    // `visualci review`'s images never expire: one refetch, then the image shows its error
    if (LOCAL && last.current > 0) return
    if (now - last.current < 20_000) return
    last.current = now
    refetch()
  }, [refetch])
}

export function PresignedImg({
  onExpired,
  className,
  ...rest
}: ImgHTMLAttributes<HTMLImageElement> & { onExpired: () => void }) {
  const [failedSrc, setFailedSrc] = useState<string | null>(null)
  const failed = failedSrc !== null && failedSrc === rest.src
  return (
    <img
      decoding="async"
      {...rest}
      className={[className, failed ? 'img-failed' : ''].filter(Boolean).join(' ')}
      onError={() => {
        setFailedSrc(rest.src ?? null)
        onExpired()
      }}
    />
  )
}
