// Types for src/__tests__/screenshots-gallery.test.ts.
import type { Model } from '@visualci-com/gallery/render'
export const GALLERY_MANIFEST: string
export const GALLERY_START: string
export const GALLERY_END: string
export type ScreenshotsGallery = { model: Model; keys: string[]; shots: number; html: string }
export function productionGallery(): Promise<ScreenshotsGallery>
export function ownGallery(dir: string, shots: string[]): Promise<string>
export function galleryMarkdown(model: Model): string
export function refreshPage(html: string, markdown: string, gallery: ScreenshotsGallery): { html: string; markdown: string }
