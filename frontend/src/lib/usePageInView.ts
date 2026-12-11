import { useEffect, type RefObject } from 'react'

/**
 * Calls `setActive` with the index of the page in view: the highest of the first `stops` pages in the band below the
 * header. An observer's call names only the pages that entered or left the band, so the pages in it are kept here. At
 * the top of the window it's the first page: while the images load, the pages below move through the band, and the
 * rail would land on whichever crossed it last (a folded page 2 in the PDF shot, 11 Dec 2026). The pages are observed
 * again when `list` changes (a key naming what's shown).
 */
export function usePageInView(
  pageRefs: RefObject<(HTMLElement | null)[]>,
  stops: number,
  setActive: (i: number) => void,
  list: string,
) {
  useEffect(() => {
    const els = pageRefs.current.slice(0, stops).filter((e): e is HTMLElement => !!e)
    if (!els.length) return
    const inBand = new Set<HTMLElement>()
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (e.isIntersecting) inBand.add(e.target as HTMLElement)
          else inBand.delete(e.target as HTMLElement)
        }
        if (window.scrollY === 0) return setActive(0)
        if (!inBand.size) return
        const top = [...inBand].reduce((a, b) => (a.getBoundingClientRect().top < b.getBoundingClientRect().top ? a : b))
        const i = Number(top.dataset.index)
        if (!Number.isNaN(i)) setActive(i)
      },
      { rootMargin: '-120px 0px -60% 0px' },
    )
    els.forEach((e) => io.observe(e))
    return () => io.disconnect()
  }, [pageRefs, stops, setActive, list])
}
