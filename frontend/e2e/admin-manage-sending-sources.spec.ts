import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const first = '00000000-0000-4000-8000-000000000001'
const second = '00000000-0000-4000-8000-000000000002'
const disabled = '00000000-0000-4000-8000-000000000003'
const schedule = '00000000-0000-4000-8000-000000000004'
const orphan = '00000000-0000-4000-8000-000000000005'
const address = '192.0.2.47'
const at = '2027-01-01T01:00:00Z'

async function fixtures(page: Page) {
  const sources = [[first, 'Source A'], [second, 'Source B'], [disabled, 'Source off']].map(([id, name]) => ({
    id, vmta_id: id, name, ip: address, ip_address: address, ehlo_domain: 'fixture.test',
    tls_mode: 'required', proxy_server: 'private-proxy.example.test', enabled: id !== disabled,
    state: 'unknown', reasons: [], day: { delivered: 0, bounced: 0, expired: 0, bounce_rate: null },
    lists_asked: false, warmup: null, providers: [], events: [],
  }))
  const groups = sources.slice(0, 2).map((s, i) => ({
    id: 'group-' + i, name: i === 0 ? 'Primary group' : 'Sibling group', enabled: true,
    members: [{ vmta_id: s.id, vmta_name: s.name, weight: 1 }],
  }))
  const rules = [{ id: 'rule-a', name: 'Primary rule', enabled: true, egress_pool: groups[0].name }]
  const warmup = {
    id: schedule, vmta_id: first, vmta_name: 'Source A', ip: address, status: 'active',
    updated_at: at, plan: [50, 100], stage: 0, stage_since: null, daily_limit: 50,
    applied: false, waits_for: 'apply', auto_resume: false, paused_by_iris: false,
    pause_reason: null as string | null, max_bounce_rate: 0.05, max_deferral_rate: 0.2, max_complaint_rate: 0.001,
  }
  const mutations: string[] = []
  let permissions: string[] | undefined
  await page.route('**/api/v1/auth/me', route => permissions ? route.fulfill({
    json: { id: 'sending-fixture-viewer', email: 'fixture@example.test', roles: [], permissions },
  }) : route.fallback())
  await page.route(/\/api\/v1\/(sending-ips|vmtas|vmta-groups|routing-rules|default-route|warmup(?:-schedules)?)(\/|\?|$)/, route => {
    const req = route.request()
    const { pathname, searchParams } = new URL(req.url())
    const path = pathname.slice('/api/v1'.length)
    const respond = (data: unknown) => route.fulfill({ json: { data } })
    if (path === '/routing-rules' || path === '/default-route') {
      if (permissions && !permissions.includes('routing:read')) {
        return route.fulfill({ status: 403, json: { error: { code: 'FORBIDDEN', message: 'Restricted fixture' } } })
      }
    }
    if (req.method() !== 'GET') {
      mutations.push(path)
      if (path.startsWith('/warmup-schedules/')) {
        expect(searchParams.get('expected_vmta_id')).toBe(warmup.vmta_id)
        expect(searchParams.get('expected_updated_at')).toBe(warmup.updated_at)
      }
      if (path === '/warmup-schedules/' + schedule + '/pause') {
        warmup.status = 'paused'
        warmup.pause_reason = 'Paused for review'
        warmup.updated_at = '2027-01-01T01:01:00Z'
        return respond(warmup)
      }
      if (path === '/warmup-schedules/' + schedule + '/resume') {
        warmup.status = 'active'
        warmup.pause_reason = null
        warmup.updated_at = '2027-01-01T01:02:00Z'
        return respond(warmup)
      }
      return route.fulfill({ status: 409, json: { error: { code: 'CONFLICT', message: 'Unexpected fixture write' } } })
    }
    if (path === '/sending-ips' || path === '/vmtas') return respond(sources)
    if (path.startsWith('/sending-ips/')) {
      const match = sources.find(s => path.endsWith(s.id))
      return match ? respond(match) : route.fulfill({ status: 404, json: { error: { code: 'NOT_FOUND', message: 'Sending source no longer exists.' } } })
    }
    if (path === '/vmta-groups') return respond(groups)
    if (path === '/routing-rules') return respond(rules)
    if (path === '/default-route') return respond({ kind: 'group', egress_pool: groups[0].name, problem: null })
    if (path === '/warmup/stats') return respond([])
    if (path === '/warmup-schedules/' + schedule + '/events') {
      return respond([{ at, kind: 'paused', actor: 'fixture@example.test', stage: 0, detail: 'Paused for review' }])
    }
    return respond([warmup, { ...warmup, id: orphan, vmta_id: null, vmta_name: null, status: 'draft', plan: [] }])
  })
  return { mutations, warmup, restrict: (...granted: string[]) => { permissions = granted } }
}

test('keeps sending identities distinct and previews dependencies before disable', async ({ admin }) => {
  const { mutations } = await fixtures(admin)
  await admin.goto('/outbound/sending-ips?address=' + address)
  await expect(admin.getByRole('link', { name: 'Source off' })).toBeVisible()
  await admin.getByRole('link', { name: 'Source A' }).click()
  await expect(admin.getByText('Primary group', { exact: true })).toBeVisible()
  await expect(admin.getByText('Sibling group', { exact: true })).toHaveCount(0)
  const href = await admin.getByRole('link', { name: 'Message activity' }).getAttribute('href')
  expect(new URL(href!, admin.url()).searchParams.get('vmta')).toBe('Source A')
  await expect(admin.getByText('private-proxy.example.test')).toHaveCount(0)
  const tabs = admin.getByRole('navigation', { name: 'VMTAs & IPs views' })
  await tabs.getByRole('link', { name: 'Groups', exact: true }).click()
  await expect(admin).toHaveURL(new RegExp('/outbound/groups[?]vmta_id=' + first + '$'))
  await expect(admin.getByText('Primary group', { exact: true })).toBeVisible()
  await expect(admin.getByText('Sibling group', { exact: true })).toHaveCount(0)
  await tabs.getByRole('link', { name: 'IP health' }).click()
  await admin.getByRole('link', { name: 'VMTA configuration' }).click()
  await expect(admin).toHaveURL(new RegExp('/outbound/vmtas[?]vmta_id=' + first + '$'))
  await admin.getByRole('table', { name: 'VMTAs' }).getByRole('row').filter({ hasText: 'Source A' })
    .getByRole('button', { name: 'Edit', exact: true }).click()
  const editor = admin.getByRole('dialog', { name: /^Edit vmta$/i })
  await editor.getByLabel('Enabled', { exact: true }).uncheck()
  await editor.getByRole('button', { name: /^Save vmta$/i }).click()
  const confirmation = admin.getByRole('dialog', { name: 'Confirm action' })
  await expect(confirmation).toContainText('Primary group')
  await expect(confirmation).toContainText('Primary rule')
  await expect(confirmation).toContainText('Default route')
  await expect(confirmation).not.toContainText('Sibling group')
  await confirmation.getByRole('button', { name: 'Cancel' }).click()
  await admin.goto('/outbound/sending-ips/' + second)
  await expect(admin.getByText('Sibling group', { exact: true })).toBeVisible()
  await expect(admin.getByText('Primary group', { exact: true })).toHaveCount(0)
  await admin.goto('/outbound/warmup')
  await expect(admin.getByText('Unassigned', { exact: true })).toBeVisible()
  expect(mutations).toEqual([])
})

test('reports dependencies that are hidden and rejects missing and unauthorized entry', async ({ admin }) => {
  const fixture = await fixtures(admin)
  fixture.restrict('vmta:read')
  await admin.goto('/outbound/sending-ips/' + first)
  await expect(admin.getByText('Primary group', { exact: true })).toBeVisible()
  await expect(admin.getByText(/dependency information is incomplete/i)).toBeVisible()
  await expect(admin.getByText('Primary rule')).toHaveCount(0)
  await admin.goto('/outbound/sending-ips/00000000-0000-4000-8000-000000000099')
  await expect(admin.getByRole('alert')).toContainText('Sending source no longer exists.')
  fixture.restrict('mail:read')
  await admin.goto('/outbound/sending-ips/' + first)
  await expect(admin.getByText('Your account does not have permission to open this view.')).toBeVisible()
  expect(fixture.mutations).toEqual([])
})

test('pauses and resumes one warm-up from both views and keeps history available to readers', async ({ admin }) => {
  const fixture = await fixtures(admin)
  await admin.goto('/outbound/sending-ips/' + first)
  await admin.getByRole('button', { name: 'Pause', exact: true }).click()
  await expect(admin.getByText('Paused for review', { exact: true })).toBeVisible()
  await admin.getByRole('button', { name: 'History', exact: true }).click()
  await expect(admin.getByText(/fixture@example.test/)).toBeVisible()
  await admin.getByRole('button', { name: 'Close', exact: true }).click()
  await admin.getByRole('link', { name: 'Open in Warm-up' }).click()
  await expect(admin.getByText('Paused for review', { exact: true })).toBeVisible()
  await expect(admin.getByText('Unassigned', { exact: true })).toHaveCount(0)
  await admin.getByRole('button', { name: 'Resume', exact: true }).click()
  await expect(admin.getByRole('button', { name: 'Pause', exact: true })).toBeVisible()
  fixture.restrict('vmta:read')
  await admin.goto('/outbound/sending-ips/' + first)
  await expect(admin.getByRole('button', { name: 'History', exact: true })).toBeVisible()
  await expect(admin.getByRole('button', { name: 'Pause', exact: true })).toHaveCount(0)
  await expect(admin.getByRole('button', { name: 'Edit', exact: true })).toHaveCount(0)
  expect(fixture.mutations).toEqual([
    '/warmup-schedules/' + schedule + '/pause',
    '/warmup-schedules/' + schedule + '/resume',
  ])
})

test('refreshes and refuses to mutate a schedule reassigned after the view opened', async ({ admin }) => {
  const fixture = await fixtures(admin)
  await admin.goto('/outbound/warmup?vmta_id=' + first + '&schedule=' + schedule)
  await expect(admin.getByRole('button', { name: 'Pause', exact: true })).toBeVisible()
  fixture.warmup.vmta_id = second
  fixture.warmup.vmta_name = 'Source B'
  await admin.getByRole('button', { name: 'Pause', exact: true }).click()
  await expect(admin.getByRole('alert')).toContainText('The warm-up changed')
  await expect(admin.getByRole('button', { name: 'Pause', exact: true })).toHaveCount(0)
  await expect(admin.getByText('Source B', { exact: true })).toHaveCount(0)
  expect(fixture.mutations).toEqual([])
})
