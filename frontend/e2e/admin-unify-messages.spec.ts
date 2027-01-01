import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const recipient = 'unified@example.test'
const message = 'unified-fixture'
const at = '2026-12-30T12:00:00Z'

async function evidence(page: Page) {
  const events = [
    { id: 'delivery', kumo_id: message, type: 'Delivery', response: '250 accepted' },
    { id: 'second', kumo_id: message, type: 'TransientFailure', response: '421 try again' },
    { id: 'first', kumo_id: message, type: 'TransientFailure', response: '421 later' },
    { id: 'orphan', kumo_id: '', type: 'Bounce', response: '550 missing ID' },
  ].map(event => ({ occurred_at: at, sender: 'sender@example.test', recipient, ...event }))
  await page.route('**/api/v1/messages?**', route => route.fulfill({ json: {
    data: [{ message_id: message, recipient, sender: 'sender@example.test', status: 'Delivery', last_event_at: at, attempts: 3 }],
    meta: { page: 1, page_size: 50, truncated: false, has_more: false },
  } }))
  await page.route('**/api/v1/mail-records?**', route =>
    route.fulfill({ json: { data: events, meta: { total: events.length, page: 1, page_size: 25 } } }))
  await page.route('**/api/v1/messages/*/investigation', route => route.fulfill({ json: { data: {
    message: { id: message, recipient, state: 'delivered', finished: true },
    recording: { facts: true, facts_now: false },
    submission: { recorded: false },
    routing: { rule: { name: 'Retired fixture rule', exists: false }, config_version: { number: 142, kept: true, current: false } },
    authentication: { dkim: null, return_address: null },
    delivery: {
      complete: true, attempt_count: 3, steps: [],
      attempts: events.slice(0, 3).reverse().map((item, index) => ({
        number: index + 1, at, result: index === 2 ? 'delivered' : 'deferred', response: item.response,
      })),
    },
  } } }))
  await page.addInitScript(() => {
    const native = window.fetch.bind(window)
    let stream: ReadableStreamDefaultController<Uint8Array> | undefined
    const clock = window as Window & { fixtureActive: number; fixtureEvent: () => void }
    clock.fixtureActive = 0
    clock.fixtureEvent = () => stream?.enqueue(new TextEncoder().encode('data: {"topic":"mail"}\n\n'))
    window.fetch = (input, init) => {
      if (String(input) !== '/api/v1/events/stream') return native(input, init)
      return Promise.resolve(new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          stream = controller
          clock.fixtureActive++
        },
        cancel() {
          stream = undefined
          clock.fixtureActive--
        },
      }), { headers: { 'content-type': 'text/event-stream' } }))
    }
  })
}

test('switches between a grouped message and live events with shared filters', async ({ admin }) => {
  await evidence(admin)
  await admin.goto('/operations/messages?recipient=unified%40example.test&sender=sender%40example.test&days=7')
  await expect(admin.getByRole('link', { name: 'Investigate', exact: true })).toHaveCount(1)
  await admin.getByRole('link', { name: 'Live events', exact: true }).click()
  await expect(admin.getByRole('link', { name: 'Investigate', exact: true })).toHaveCount(3)
  expect(new URL(admin.url()).searchParams.get('recipient')).toBe(recipient)
  expect(new URL(admin.url()).searchParams.has('sender')).toBe(false)
  await expect(admin.getByText('Filters kept in Search · Sender')).toBeVisible()
  const active = () => admin.evaluate(() => (window as Window & { fixtureActive: number }).fixtureActive)
  await expect.poll(active).toBe(1)
  await admin.getByRole('button', { name: 'Pause', exact: true }).click()
  await admin.evaluate(() => {
    const send = (window as Window & { fixtureEvent: () => void }).fixtureEvent
    send()
    send()
  })
  await expect(admin.getByRole('button', { name: /2 new events/ })).toBeVisible()
  await admin.getByRole('button', { name: 'Resume', exact: true }).click()
  await expect(admin.getByRole('button', { name: /2 new events/ })).toHaveCount(0)
  await admin.getByRole('navigation', { name: 'Messages views' }).getByRole('link', { name: 'Search', exact: true }).click()
  await expect(admin.getByLabel('Sender', { exact: true })).toHaveValue('sender@example.test')
  await expect.poll(active).toBe(0)
})

test('investigates directly from both lists and keeps unlinked event evidence', async ({ admin }) => {
  await evidence(admin)
  await admin.goto('/operations/messages?recipient=unified%40example.test')
  await admin.getByRole('link', { name: 'Investigate', exact: true }).press('Enter')
  await expect(admin.getByRole('heading', { name: 'Message investigation' })).toBeVisible()
  await expect(admin.getByText('Attempt 3', { exact: true })).toBeVisible()
  await expect(admin.getByRole('link', { name: 'Version 142' })).toHaveAttribute('href', /version=142/)
  await expect(admin.getByRole('link', { name: 'Retired fixture rule' })).toHaveCount(0)
  await admin.getByRole('button', { name: 'Back to Message Search' }).click()
  await expect(admin.getByRole('link', { name: 'Investigate', exact: true })).toBeFocused()

  await admin.getByRole('link', { name: 'Live events', exact: true }).click()
  await expect(admin).toHaveURL(/\/operations\/mail-logs\?/)
  await expect(admin.getByRole('link', { name: 'Investigate', exact: true })).toHaveCount(3)
  const delivery = admin.getByRole('link', { name: 'Investigate', exact: true }).first()
  await delivery.press('Enter')
  await expect(admin.getByText('Attempt 3', { exact: true })).toBeVisible()
  await admin.getByRole('button', { name: 'Back to Live events' }).click()
  await expect(delivery).toBeFocused()
  await admin.getByRole('button', { name: /View Bounce record/ }).click()
  await admin.getByRole('button', { name: 'Timeline', exact: true }).click()
  await expect(admin.getByText(/no recorded message ID/)).toBeVisible()
  await admin.getByRole('button', { name: 'Record', exact: true }).click()
  await expect(admin.getByRole('dialog')).toContainText('550 missing ID')
})
