import { expect, test as base } from '@playwright/test'

export const test = base.extend<{ admin: import('@playwright/test').Page }>({
  admin: async ({page}, use) => {
    base.skip(process.env.IRIS_E2E_RUN !== '1', 'Requires an isolated Iris stack')
    await page.goto('/login')
    await page.getByLabel(/email/i).fill(process.env.IRIS_E2E_EMAIL!)
    await page.getByLabel(/password/i).fill(process.env.IRIS_E2E_PASSWORD!)
    await page.getByRole('button',{name:/Continue/i}).click()
    await expect(page).toHaveURL(/\/$|\/dashboard/)
    await use(page)
  },
})
export { expect }
