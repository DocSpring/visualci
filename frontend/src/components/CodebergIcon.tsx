import type { SVGProps } from 'react'

/** Codeberg's mark (codeberg.org/Codeberg/Design, CC0), the "sky" shape panel.rs draws on the server's pages, in the
 * current colour and on Phosphor's 256 grid, so it sits beside GitHub's and GitLab's marks at the same size. */
export function CodebergIcon({ size = 16, ...props }: { size?: number } & SVGProps<SVGSVGElement>) {
  return (
    <svg width={size} height={size} viewBox="0 0 256 256" fill="currentColor" {...props}>
      <path d="M128,31.5c-70.69,0-128,57.31-128,128c0,24.05,6.77,47.61,19.54,67.98l106.72-137.97c0.77-1,2.7-1,3.46,0l106.72,137.97c12.77-20.38,19.55-43.94,19.55-67.99c0-70.69-57.31-128-128-128z" />
    </svg>
  )
}
