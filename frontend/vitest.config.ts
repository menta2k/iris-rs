import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins: [vue()],
  test: {
    environment: 'jsdom',
    globals: true,
    // Unit tests live in tests/; Playwright specs in e2e/ run via `npm run e2e`.
    include: ['tests/**/*.spec.ts'],
    exclude: ['e2e/**', 'node_modules/**'],
    // A concrete origin so jsdom exposes a usable localStorage (opaque origins don't).
    environmentOptions: { jsdom: { url: 'http://localhost/' } },
    setupFiles: ['./tests/setup.ts'],
  },
})
