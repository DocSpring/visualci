import { appUrl } from './hosts'

/** VisualCI's public demo project (`demo:reset` rebuilds it every night): anyone can look, nobody outside can change it. */
export const DEMO = { org: 'visualci', project: 'demo' } as const
export const DEMO_PATH = `/${DEMO.org}/${DEMO.project}`
export const demoUrl = () => appUrl(DEMO_PATH)
export const isDemoPath = (path: string) => path === DEMO_PATH || path.startsWith(`${DEMO_PATH}/`)
