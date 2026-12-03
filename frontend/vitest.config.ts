import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'

// Component snapshots for VisualCI's own CI. The snapshot files are gitignored: CI runs `vitest run -u` and sends them
// with `visualci upload --from vitest`, so VisualCI holds the baselines and a changed snapshot waits for review.
export default defineConfig({
  plugins: [react()],
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
  },
})
