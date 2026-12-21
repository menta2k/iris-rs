import { expect, test } from '@playwright/test'

// US2 e2e: an operator configures a VMTA and applies the KumoMTA config.
// Requires a running stack (IRIS_E2E_RUN=1 + a bootstrapped owner). Skipped
// otherwise so the default unit test run doesn't depend on a live backend.
const RUN = process.env.IRIS_E2E_RUN === '1'
const EMAIL = process.env.IRIS_E2E_EMAIL ?? 'owner@example.com'
const PASSWORD = process.env.IRIS_E2E_PASSWORD ?? 'change-me-please-123'

test.describe('outbound config + apply', () => {
  test.skip(!RUN, 'set IRIS_E2E_RUN=1 with a live stub stack to run e2e')

  test.beforeEach(async ({ page }) => {
    await page.goto('/login')
    await page.getByLabel(/email/i).fill(EMAIL)
    await page.getByLabel(/password/i).fill(PASSWORD)
    await page.getByRole('button', { name: /sign in|log in/i }).click()
    await expect(page).toHaveURL(/\/$|\/dashboard/)
  })

  test('create a VMTA, preview and apply the policy', async ({ page }) => {
    await page.goto('/outbound/vmtas')
    await expect(page.getByRole('heading', { name: 'VMTAs' })).toBeVisible()

    const unique = `vmta-${Date.now()}`
    await page.getByLabel('Name').fill(unique)
    await page.getByLabel('IP address').fill('10.0.0.42')
    await page.getByLabel('EHLO domain').fill('mail.example.com')
    await page.getByRole('button', { name: 'Create' }).click()
    await expect(page.getByText(unique)).toBeVisible()

    await page.goto('/operations/kumo-config')
    await expect(page.getByRole('heading', { name: 'KumoMTA Config' })).toBeVisible()
    await expect(page.locator('pre')).toContainText("kumo.on('init'")
    await expect(page.locator('pre')).toContainText(unique)

    await page.getByRole('button', { name: 'Apply' }).click()
    await expect(page.getByText(/Applied \((restarted|reloaded)\)/)).toBeVisible()
  })
})
