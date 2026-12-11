"use client";
// The client half: the gallery's HTML, as the server rendered it, in a <div>, brought to life by @visualci-com/gallery's
// hydrate() once React has the element. React never changes what's inside (the same string on the server and in the
// browser), so hydrate() can set its attributes freely. Unmounting lets the gallery's listeners go.
import { useEffect, useRef } from "react";
import { hydrate } from "@visualci-com/gallery";

export interface GalleryMarkupProps {
  /** The gallery's HTML: `render(await load(options))` from @visualci-com/gallery/render, or the Gallery component's. */
  html: string;
}

export function GalleryMarkup({ html }: GalleryMarkupProps) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const gallery = hydrate(ref.current!);
    return () => gallery.destroy();
  }, [html]);
  return <div ref={ref} dangerouslySetInnerHTML={{ __html: html }} />;
}
