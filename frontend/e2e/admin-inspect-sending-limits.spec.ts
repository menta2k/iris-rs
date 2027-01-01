import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const vmta = '00000000-0000-4000-8000-000000000048'
const base = '/outbound/sending-ips/' + vmta
const at = '2027-01-01T10:00:00Z'

async function fixture(page: Page) {
  let phase = 0
  let allowed: string[] | undefined
  const requests: string[] = []
  const writes: string[] = []
  await page.route('**/api/v1/auth/me', route => allowed
    ? route.fulfill({ json: { id: 'limits-reader', email: 'reader@example.test', roles: [], permissions: allowed } })
    : route.fallback())
  await page.route(/\/api\/v1\/sending-ips(?:\/|\?|$)/, route => {
    const req = route.request()
    const { pathname, searchParams } = new URL(req.url())
    if (req.method() !== 'GET') {
      writes.push(pathname)
      return route.fulfill({ status: 405 })
    }
    const source = { vmta_id: vmta, name: 'Limit fixture', ip: '192.0.2.48', enabled: true, ehlo_domain: 'fixture.test',
      state: 'unknown', reasons: [], lists_asked: false, warmup: null, providers: [], events: [] }
    if (pathname === '/api/v1/sending-ips') return route.fulfill({ json: { data: [source] } })
    if (!pathname.includes(vmta)) return route.fulfill({ status: 404, json: { error: { code: 'NOT_FOUND', message: 'No such VMTA' } } })
    if (!pathname.endsWith('/limits')) return route.fulfill({ json: { data: source } })
    const node = searchParams.get('node_id')
    requests.push(node ?? 'overview')
    const visible = !allowed || allowed.includes('cluster:read')
    if (node && !visible) return route.fulfill({ status: 403 })
    return route.fulfill({ json: { data: {
      vmta_id: vmta, node_id: node, observed_at: at, enabled: true, schedule: 'active', valkey: phase === 3 ? 'degraded' : 'unknown',
      limits: [
        { key: 'daily_allowance', unit: 'messages_per_day', origin: 'Warm-up schedule', configured: 120, applied: null, reason: 'Quota counters are unavailable.' },
        { key: 'warmup_rate', unit: 'messages_per_hour', origin: 'Warm-up refill', configured: 4.5, applied: node ? 4.5 : null, reason: 'Select a node for recorded policy.' },
        { key: 'connections', unit: 'connections', origin: 'Connection policy', configured: 17, applied: node ? 17 : null, reason: 'Select a node for recorded policy.' },
      ],
      allocation: {
        mode: phase >= 2 ? 'shared' : 'split', parts: phase >= 2 ? 1 : 2, participants: 2, adopted: phase === 0 ? 0 : phase === 1 ? 1 : 2,
        saved_shared: true, published_shared: phase > 0,
        nodes: visible ? [{ id: 'edge-a', maintenance: false, adoption: phase ? 'current' : 'missing' },
          { id: 'edge-b', maintenance: true, adoption: phase >= 2 ? 'current' : 'missing' }] : null,
      },
      usage: null, warnings: phase === 3 ? ['Valkey is degraded. Live enforcement is unavailable.'] : [],
    } } })
  })
  return { requests, writes, next: () => { phase++ }, restrict: (...permissions: string[]) => { allowed = permissions } }
}

test('explains independent limits and never invents a remaining allowance', async ({ admin }) => {
  const mock = await fixture(admin)
  await admin.goto(base)
  const limits = admin.getByRole('region', { name: 'Effective sending limits' })
  await expect(limits.getByText('120 messages / day', { exact: true })).toBeVisible()
  await expect(limits.getByText('4.5 messages / hour', { exact: true })).toBeVisible()
  await expect(limits.getByText('17 connections', { exact: true })).toBeVisible()
  await expect(limits.getByText(/remaining allowance is unknown/i)).toBeVisible()
  await expect(limits.getByText('Warm-up schedule', { exact: true })).toBeVisible()
  expect(mock.writes).toEqual([])
})

test('tracks split and shared adoption, maintenance, degradation and role scope', async ({ admin }) => {
  const mock = await fixture(admin)
  await admin.goto(base)
  const limits = admin.getByRole('region', { name: 'Effective sending limits' })
  await expect(limits.getByText('Divided into 2 parts')).toBeVisible()
  await expect(limits.getByText(/0 of 2 nodes/)).toBeVisible()
  await expect(limits.getByText(/edge-b.*maintenance/i)).toBeVisible()
  mock.next()
  await limits.getByRole('button', { name: 'Refresh limits' }).click()
  await expect(limits.getByText(/1 of 2 nodes/)).toBeVisible()
  await expect(limits.getByText('Divided into 2 parts')).toBeVisible()
  mock.next()
  await limits.getByLabel('Policy on node').selectOption('edge-a')
  await expect(limits.getByText('Shared across nodes')).toBeVisible()
  await expect(limits.getByText(/2 of 2 nodes/)).toBeVisible()
  expect(mock.requests).toContain('edge-a')
  mock.next()
  await limits.getByRole('button', { name: 'Refresh limits' }).click()
  await expect(limits.getByText(/Valkey is degraded/)).toBeVisible()
  await expect(limits.getByText(/remaining allowance is unknown/i)).toBeVisible()
  mock.restrict('vmta:read')
  await admin.goto(base)
  await expect(limits.getByText('Shared across nodes')).toBeVisible()
  await expect(limits.getByLabel('Policy on node')).toHaveCount(0)
  await expect(limits.getByRole('link', { name: 'Deployment status' })).toHaveCount(0)
  await admin.goto('/outbound/sending-ips/00000000-0000-4000-8000-000000000049')
  await expect(admin.getByRole('alert')).toContainText('No such VMTA')
  mock.restrict('mail:read')
  await admin.goto(base)
  await expect(admin.getByText('Your account does not have permission to open this view.')).toBeVisible()
  expect(mock.writes).toEqual([])
})
