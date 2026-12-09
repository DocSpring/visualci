import type { Plugin } from 'vite'
export const ICON_WEIGHTS: string[]
/** One Phosphor icon's definitions with only `keep`'s weights. */
export function keepWeights(code: string, keep?: string[]): string
/** The Vite plugin that cuts Phosphor's definitions to the app's weights. */
export function iconWeights(): Plugin
