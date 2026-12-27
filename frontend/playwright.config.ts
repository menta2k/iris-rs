import { defineConfig, devices } from '@playwright/test'

// E2E runs against a locally served build. `IRIS_E2E_BASE_URL` points at a stack
// started with the stub MTA (see quickstart.md); when unset, the tests are
// skipped so unit CI stays fast.
const baseURL = process.env.IRIS_E2E_BASE_URL ?? 'http://localhost:5173'

export default defineConfig({
  testDir: './e2e',
  timeout: 30_000,
  fullyParallel: true,
  reporter: 'list',
  use: {
    baseURL,
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
  },
  projects: [
    { name: 'chromium', testIgnore: '**/admin-*.spec.ts', use: devices['Desktop Chrome'] },
    {
      name: 'admin-chromium',
      testMatch: '**/admin-*.spec.ts',
      use: { ...devices['Desktop Chrome'], trace: 'off', screenshot: 'off', video: 'off' },
    },
  ],
})
