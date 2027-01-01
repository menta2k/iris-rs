import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const responses = ['452 4.2.2 mailbox full', '550 5.1.1 user unknown', '554 sender blocked']
const labels = ['Mailbox full', 'Mailbox does not exist', 'Our IP or domain is blocked']
const at = '2026-12-30T12:00:00Z'

async function bounceFixtures(page: Page) {
  const submitted: string[] = []
  const mutations: string[] = []
  page.on('request', request => {
    const path = new URL(request.url()).pathname
    if (request.method() !== 'GET' && /\/api\/v1\/(bounce-rules|suppressions)/.test(path) && !path.endsWith('/test') && !path.endsWith('/preview')) mutations.push(path)
  })
  await page.route('**/api/v1/bounces?**', route => route.fulfill({ json: {
    data: responses.map((response, i) => ({
      id: String(i), recipient: `person-${i}@fixture.test`, domain: 'fixture.test', classification: 'Bounce',
      cause: ['mailbox_full', 'mailbox_missing', 'sender_blocked'][i], response, occurred_at: at,
    })),
    meta: { total: 3, page: 1, page_size: 50 },
  } }))
  await page.route('**/api/v1/bounce-rules', route => route.fulfill({ json: { data: [] } }))
  await page.route('**/api/v1/suppression-causes', route => route.fulfill({ json: { data: [], meta: { days: 7 } } }))
  await page.route('**/api/v1/suppression-causes/events', route => route.fulfill({ json: { data: [] } }))
  await page.route('**/api/v1/bounce-rules/test', route => {
    const { response } = route.request().postDataJSON()
    submitted.push(response)
    const label = labels[responses.indexOf(response)]
    return route.fulfill({ json: { data: {
      cause_label: label, outcome: 'as_before', action: 'none',
      summary: label + ' · fixture decision', explanation: 'No suppression.',
      effective: { action: 'none', threshold: null, ttl_secs: null, policy: null },
    } } })
  })
  await page.route('**/api/v1/bounce-rules/preview', route => route.fulfill({ json: {
    data: { sampled: 2, changed: 1, unchanged: 1, cause_changed: 1, action_changed: 0 },
  } }))
  await page.route('**/api/v1/suppressions/lookup?**', route => route.fulfill({ json: { data: {
    address: 'person-0@fixture.test', suppressed: false, entries: [], mail_visible: true, recent: [],
    decisions: [{ at, cause: 'mailbox_full', target: 'person-0@fixture.test', suppressed: false }],
  } } }))
  return { submitted, mutations }
}

test('uses the same SMTP decision across bounces, rules and causes without a write', async ({ admin }) => {
  const { submitted, mutations } = await bounceFixtures(admin)
  await admin.goto('/operations/bounces')
  for (const [i, response] of responses.entries()) {
    await admin.getByRole('row').filter({ hasText: response }).getByRole('button', { name: 'Test reply' }).click()
    const tester = admin.getByRole('dialog', { name: 'Test bounce reply' })
    await expect(tester.getByLabel('What the server answered')).toHaveValue(response)
    await tester.getByRole('button', { name: 'Test', exact: true }).click()
    await expect(tester.getByRole('status')).toHaveText(labels[i] + ' · fixture decision')
    await tester.getByRole('button', { name: 'Close tester' }).click()
  }
  for (const path of ['/operations/bounce-rules', '/operations/suppression-causes']) {
    await admin.goto(path)
    for (const [i, response] of responses.entries()) {
      await admin.getByLabel('What the server answered').fill(response)
      await admin.getByRole('button', { name: 'Test', exact: true }).click()
      await expect(admin.getByText(labels[i] + ' · fixture decision')).toBeVisible()
      expect(new URL(admin.url()).search).toBe('')
    }
  }
  expect(submitted).toEqual([...responses, ...responses, ...responses])
  expect(mutations).toEqual([])
})

test('previews an unsaved draft and opens recorded suppression decisions', async ({ admin }) => {
  const { mutations } = await bounceFixtures(admin)
  await admin.goto('/operations/bounce-rules')
  await admin.getByRole('button', { name: 'Add rule' }).click()
  await admin.getByLabel('Answer contains').fill('mailbox full')
  await admin.getByRole('button', { name: 'Preview draft' }).click()
  await expect(admin.getByText(/2 sampled · 1 changed · 1 unchanged/)).toBeVisible()
  await admin.getByRole('button', { name: 'Cancel', exact: true }).click()
  await expect(admin.getByText(/2 sampled/)).toHaveCount(0)
  await admin.goto('/operations/bounces')
  await admin.getByRole('row').filter({ hasText: responses[0] }).getByRole('link', { name: 'Suppression history' }).click()
  await expect(admin.getByRole('heading', { name: 'Recorded suppression decisions' })).toBeVisible()
  await expect(admin.getByText(/Watch only · person-0@fixture.test/)).toBeVisible()
  expect(mutations).toEqual([])
})

test('mail-only and suppression-only roles see only their own tools', async ({ admin }) => {
  let permissions = ['mail:read']
  await bounceFixtures(admin)
  await admin.route('**/api/v1/auth/me', route => route.fulfill({
    json: { id: 'limited', email: 'limited@example.test', roles: [], permissions },
  }))
  await admin.goto('/operations/bounces')
  await expect(admin.getByText(responses[0], { exact: true })).toBeVisible()
  await expect(admin.getByRole('button', { name: 'Test reply' })).toHaveCount(0)
  permissions = ['suppression:read', 'suppression:write']
  await admin.goto('/operations/bounce-rules')
  await admin.getByRole('button', { name: 'Add rule' }).click()
  await expect(admin.getByRole('button', { name: 'Preview draft' })).toHaveCount(0)
})
