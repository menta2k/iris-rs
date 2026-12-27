import { test, expect } from './admin-helper'

test('reconnect catches up with filtered mail and can be stopped', async ({ admin }) => {
  let offline = true
  await admin.route('**/api/v1/events/stream', route => offline
    ? route.fulfill({ status: 503 })
    : route.continue())
  await admin.route('**/api/v1/mail-records*', route => {
    const domain = new URL(route.request().url()).searchParams.get('domain')
    const data = offline || domain !== 'example.test' ? [] : [
      { id: 'caught-up', type: 'Delivery', recipient: 'caught-up@example.test' },
    ]
    return route.fulfill({ json: { data, meta: { total: data.length, page: 1, page_size: 25 } } })
  })
  await admin.goto('/operations/mail-logs?domain=example.test')
  await expect(admin.getByText('Retrying…')).toBeVisible()
  await expect(admin.getByText('No records.')).toBeVisible()
  offline = false
  await expect(admin.getByText('caught-up@example.test')).toBeVisible({ timeout: 10000 })
  await admin.getByRole('button', { name: /Live \(/ }).click()
  await expect(admin.getByText('Live off')).toBeVisible()
})
