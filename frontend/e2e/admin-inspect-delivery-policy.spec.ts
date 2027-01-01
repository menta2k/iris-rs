import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const vmta = '00000000-0000-4000-8000-000000000049'
const rule = '00000000-0000-4000-8000-000000000050'
const path = '/tools/simulator'

async function fixture(page: Page) {
  let allowed: string[] | undefined
  let pruned = false
  let delay: Promise<void> | undefined
  const requests: { message: { recipient: string; headers: { name: string; value: string }[] }; targets: (string | number)[]; inspect: boolean; source_id?: string }[] = []
  const writes: string[] = []
  page.on('request', req => {
    const endpoint = new URL(req.url()).pathname
    if (req.method() !== 'GET' && /\/api\/v1\/(kumo-config\/apply|vmtas|routing-rules|simulator\/tests|inject)(?:\/|$)/.test(endpoint)) writes.push(endpoint)
  })
  await page.route('**/api/v1/auth/me', route => allowed
    ? route.fulfill({ json: { id: 'routing-viewer', email: 'routing@example.test', roles: [], permissions: allowed } })
    : route.fallback())
  await page.route('**/api/v1/kumo-config/versions?**', route => route.fulfill({
    json: { data: [{ version: 1, active: false }], meta: { total: 1 } },
  }))
  await page.route('**/api/v1/sending-ips', route => route.fulfill({
    json: { data: [{ vmta_id: vmta, name: 'Bulk source', ip: '192.0.2.49' }] },
  }))
  await page.route('**/api/v1/simulator/tests', route => route.fulfill({ json: { data: [] } }))
  // Every evaluation is intercepted. The test only submits synthetic mail context.
  await page.route('**/api/v1/simulator/run', async route => {
    const body = route.request().postDataJSON() as typeof requests[number]
    requests.push(body)
    if (delay) await delay
    if (pruned && body.targets.includes(1)) {
      return route.fulfill({ status: 404, json: { error: { code: 'NOT_FOUND', message: 'There is no version 1' } } })
    }
    const header = body.message.headers.find(h => h.name.toLowerCase() === 'x-class')
    const bulk = header?.value === 'bulk'
    const sources = bulk ? [['Bulk source', 0.75], ['Sibling', 0.25]] : [['Fallback', 1]]
    const results = body.targets.map(target => ({
      target,
      revision: target === 'pending' ? 'pending-rev' : 'active-rev',
      result: {
        decision: 'accepted', code: null, text: null, pool: bulk ? 'weighted' : 'fallback', queue: null,
        listener: null, route: null, destination: null, signatures: [], sender_after: null, headers_added: [], steps: [], unknown: [],
        sources: sources.map(([name, share]) => ({ name, share, ip: null, proxy: null, tls: target === 'pending' ? 'Required' : 'Opportunistic', ehlo: 'fixture.test', limits: [] })),
      },
      evidence: {
        route_origin: bulk ? 'rule' : 'default', rule_id: bulk ? rule : null, rule_name: bulk ? 'Bulk mail' : null,
        missing_headers: header ? [] : ['X-Class'], source_selection: body.source_id ? bulk ? 'possible' : header ? 'excluded' : 'unknown' : null,
        version: target === 1 ? 1 : null, node: null, shaping: false, limits_origin: 'policy',
      },
    }))
    return route.fulfill({ json: { data: { results, differences: body.targets.length === 2 ? ['sources'] : [], observations: {} } } })
  })
  return { requests, writes, expire: () => { pruned = true }, restrict: (...p: string[]) => { allowed = p },
    hold: (promise: Promise<void>) => { delay = promise } }
}

test('opens lookup from routing and explains missing context and weighted candidates', async ({ admin }) => {
  const mock = await fixture(admin)
  await admin.goto('/outbound/routing')
  await admin.getByRole('link', { name: 'Inspect delivery policy' }).click()
  await expect(admin).toHaveURL(new RegExp(path + '$'))
  await admin.getByLabel('Recipient', { exact: true }).fill('person@fixture.test')
  await admin.getByRole('combobox', { name: 'Compare with', exact: true }).selectOption('')
  await admin.getByRole('combobox', { name: 'Source to inspect' }).selectOption(vmta)
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  const result = admin.getByRole('region', { name: 'Delivery policy result' })
  await expect(result.getByText('Default route', { exact: true })).toBeVisible()
  await expect(result.getByText(/Missing routing context.*X-Class/i)).toBeVisible()
  await admin.getByLabel('Headers, one a line').fill('X-Class: bulk')
  await expect(result).toHaveCount(0)
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  await expect(result.getByRole('link', { name: 'Bulk mail' })).toBeVisible()
  await expect(result.getByText(/Bulk source.*75%/)).toBeVisible()
  await expect(result.getByText(/Sibling.*25%/)).toBeVisible()
  await admin.getByLabel('Headers, one a line').fill('X-Class: other')
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  await expect(result.getByText(/selected source is excluded/i)).toBeVisible()
  expect(mock.requests).toHaveLength(3)
  expect(mock.requests.every(r => r.inspect && r.source_id === vmta)).toBe(true)
  expect(new URL(admin.url()).search).toBe('')
  expect(mock.writes).toEqual([])
})

test('compares TLS and reports an expired historical revision without substituting another', async ({ admin }) => {
  const mock = await fixture(admin)
  await admin.goto('/outbound/blueprints')
  await admin.getByRole('link', { name: 'Inspect delivery policy' }).click()
  await admin.getByLabel('Recipient', { exact: true }).fill('person@fixture.test')
  await admin.getByLabel('Headers, one a line').fill('X-Class: bulk')
  await admin.getByRole('combobox', { name: 'Configuration', exact: true }).selectOption({ label: 'v1' })
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  const result = admin.getByRole('region', { name: 'Delivery policy result' })
  await expect(result.getByRole('link', { name: 'Version 1' })).toBeVisible()
  await expect(result.getByText(/TLS.*Opportunistic.*Required/).first()).toBeVisible()
  expect(mock.requests[0].targets).toEqual([1, 'pending'])
  mock.expire()
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  await expect(admin.getByRole('alert')).toContainText('There is no version 1')
  await expect(result).toHaveCount(0)
  await admin.getByRole('button', { name: 'Use active configuration' }).click()
  await expect(admin.getByRole('combobox', { name: 'Configuration', exact: true })).toHaveValue('active')
  expect(mock.requests).toHaveLength(2)
  mock.restrict('routing:read')
  await admin.goto(path + '?version=1')
  await expect(admin.getByRole('combobox', { name: 'Configuration', exact: true }).locator('option', { hasText: 'v1' })).toHaveCount(0)
  expect(mock.writes).toEqual([])
})

test('discards an evaluation after its inputs change', async ({ admin }) => {
  const mock = await fixture(admin)
  let release!: () => void
  mock.hold(new Promise<void>(resolve => { release = resolve }))
  await admin.goto(path)
  await admin.getByLabel('Recipient', { exact: true }).fill('old@fixture.test')
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  await expect.poll(() => mock.requests.length).toBe(1)
  await admin.getByLabel('Recipient', { exact: true }).fill('new@fixture.test')
  release()
  await expect(admin.getByRole('button', { name: 'Simulate', exact: true })).toBeEnabled()
  const result = admin.getByRole('region', { name: 'Delivery policy result' })
  await expect(result).toHaveCount(0)
  await admin.getByRole('button', { name: 'Simulate', exact: true }).click()
  await expect(result).toBeVisible()
  expect(mock.requests[1].message.recipient).toBe('new@fixture.test')
})
