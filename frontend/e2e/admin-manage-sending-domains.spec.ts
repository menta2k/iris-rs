import type { Page } from '@playwright/test'
import { test, expect } from './admin-helper'

const pending = 'pending.test'
const active = 'active.test'
const legacy = 'zz-legacy.test'
const at = '2026-12-30T12:00:00Z'

async function inventory(page: Page, options = { keysUnavailable: false }) {
  const calls = { starts: 0, checks: 0, rotations: 0, scopes: [] as (string | null)[] }
  const onboardings = [
    { domain: pending, state: 'in_progress' }, { domain: active, state: 'active' },
  ]
  const keys = [
    { domain: 'Active.TEST.', id: 'key-1', selector: 's1', enabled: true },
    { domain: active, id: 'key-2', selector: 's2', enabled: false },
    { domain: legacy, id: 'legacy', selector: 'old', enabled: true },
    ...Array.from({ length: 26 }, (_, n) => ({
      domain: `source-${n}.test`, id: `fixture-${n}`, selector: 'mail', enabled: true,
    })),
  ]
  await page.route('**/api/v1/onboardings', route => {
    if (route.request().method() === 'POST') calls.starts++
    return route.fulfill({ json: { data: onboardings } })
  })
  await page.route('**/api/v1/onboardings/*', route => route.fulfill({ json: { data: {
    onboarding: { domain: pending, state: 'in_progress', listeners: [], skipped: [] },
    steps: [{ key: 'domain', step: 1, title: 'Add domain', status: 'done' }],
    next_step: 'domain', records: [], pending_changes: true,
    dkim: { selector: 'pending', enabled: true },
  } } }))
  await page.route('**/api/v1/dkim-domains', route => options.keysUnavailable
    ? route.fulfill({ status: 503, json: { error: { code: 'UNAVAILABLE', message: 'Unavailable' } } })
    : route.fulfill({ json: { data: keys } }))
  await page.route('**/api/v1/domains/health', route => route.fulfill({ json: {
    data: [{
      id: 'key-1', domain: active, selector: 's1', status: 'ok', checked_at: at, results: [],
      rotation: calls.rotations ? {
        state: 'pending', selector: 'next', record: { name: 'next._domainkey.active.test', value: 'public DNS record' },
      } : null,
    }],
  } }))
  await page.route('**/api/v1/domains/*/health/changes', route => route.fulfill({ json: { data: [] } }))
  await page.route('**/api/v1/dkim-domains/key-1/rotation', route => {
    calls.rotations++
    return route.fulfill({ json: { data: {} } })
  })
  await page.route('**/api/v1/routing-rules', route => route.fulfill({ json: { data: [
    { id: 'right', name: 'Active sender rule', match_type: 'sender_domain', match_sender_domain: active, priority: 1 },
    { id: 'wrong', name: 'Unrelated rule', match_type: 'sender_domain', match_sender_domain: pending, priority: 2 },
  ] } }))
  await page.route('**/api/v1/dmarc/reports?**', route => {
    const scope = new URL(route.request().url()).searchParams.get('domain')
    calls.scopes.push(scope)
    const reports = [active, pending].filter(name => !scope || name === scope).map(domain => ({
      id: domain, report_id: domain + '-report', org_name: 'Fixture reporter', domain, received_at: at, records: [],
    }))
    return route.fulfill({ json: { data: reports, meta: { total: reports.length, page: 1, page_size: 50 } } })
  })
  await page.route('**/api/v1/domain-check', route => {
    calls.checks++
    const { domain, selector } = route.request().postDataJSON()
    return route.fulfill({ json: { data: { domain, ready: true, checks: {
      mx: { ok: true, hosts: [] }, spf: { ok: true }, dkim: { ok: true, selector, name: selector + '._domainkey.' + domain },
    } } } })
  })
  return calls
}

test('joins domains across sources and resumes setup without a second create', async ({ admin }) => {
  const calls = await inventory(admin)
  await admin.goto('/domain-safety/onboarding')
  await expect(admin.getByRole('heading', { name: 'Sending Domains' })).toBeVisible()
  await expect(admin.getByRole('link', { name: active, exact: true })).toHaveCount(1)
  await expect(admin.getByText('Selectors · s1, s2')).toBeVisible()
  await admin.getByRole('button', { name: 'Next page', exact: true }).click()
  await expect(admin.getByRole('link', { name: legacy, exact: true })).toBeVisible()
  await admin.getByRole('searchbox', { name: 'Find a domain' }).fill('PENDING')
  await expect(admin.getByRole('link', { name: 'Resume setup' })).toBeVisible()
  await admin.getByRole('button', { name: 'Add domain', exact: true }).click()
  await admin.getByLabel('Domain your mail is sent from').fill('PENDING.TEST')
  await admin.getByRole('button', { name: 'Start or resume setup' }).click()
  await expect(admin.getByRole('heading', { name: 'Set up pending.test' })).toBeVisible()
  await admin.reload()
  await expect(admin.getByText('1 of 1 steps done', { exact: false })).toBeVisible()
  expect(calls.starts).toBe(0)
})

test('keeps domain context for keys, DNS, sending rules and reports', async ({ admin }) => {
  const calls = await inventory(admin)
  await admin.goto('/domain-safety/health?domain=active.test')
  await admin.getByRole('button', { name: 'Key and history' }).click()
  await admin.getByLabel('New selector').fill('next')
  await admin.getByRole('button', { name: 'Make a new key' }).click()
  await expect(admin.getByText('next._domainkey.active.test')).toBeVisible()
  expect(calls.rotations).toBe(1)
  await admin.getByRole('link', { name: 'Manual DNS check' }).click()
  await expect(admin.getByLabel('Domain', { exact: true })).toHaveValue(active)
  await expect(admin.getByLabel('DKIM selector')).toHaveValue('s1')
  await admin.getByLabel('Domain', { exact: true }).fill('unregistered.test')
  await admin.getByRole('button', { name: 'Check', exact: true }).click()
  await expect(admin.getByRole('heading', { name: /unregistered.test/ })).toBeVisible()
  expect(calls.checks).toBe(1)
  expect(calls.starts).toBe(0)
  const tabs = admin.getByRole('navigation', { name: 'Sending domains views' })
  await tabs.getByRole('link', { name: 'DKIM keys' }).click()
  await expect(admin.getByRole('cell', { name: 's2', exact: true })).toBeVisible()
  await expect(admin.getByRole('cell', { name: 'old', exact: true })).toHaveCount(0)
  await admin.getByRole('link', { name: 'Sending rules' }).click()
  await expect(admin.getByText('Active sender rule', { exact: true })).toBeVisible()
  await expect(admin.getByText('Unrelated rule', { exact: true })).toHaveCount(0)
  await admin.getByRole('link', { name: 'Domain health', exact: true }).last().click()
  await tabs.getByRole('link', { name: 'DMARC reports' }).click()
  await expect(admin.getByText('active.test-report', { exact: true })).toBeVisible()
  await expect(admin.getByText('pending.test-report', { exact: true })).toHaveCount(0)
  expect(calls.scopes.at(-1)).toBe(active)
})

test('keeps partial inventory usable and gives reports-only readers DMARC access', async ({ admin }) => {
  let permissions = ['dkim:read']
  const requests: string[] = []
  await inventory(admin, { keysUnavailable: true })
  await admin.route('**/api/v1/auth/me', route => route.fulfill({
    json: { id: 'limited', email: 'limited@example.test', roles: [], permissions },
  }))
  admin.on('request', request => requests.push(new URL(request.url()).pathname))
  await admin.goto('/domain-safety/onboarding')
  await expect(admin.getByText('Inventory incomplete', { exact: false })).toBeVisible()
  await expect(admin.getByRole('link', { name: pending, exact: true })).toBeVisible()
  await expect(admin.getByRole('button', { name: 'Add domain' })).toHaveCount(0)
  expect(requests.some(path => path.startsWith('/api/v1/dmarc/'))).toBe(false)
  permissions = ['mail:read']
  requests.length = 0
  await admin.goto('/operations/dmarc')
  await expect(admin.getByText('active.test-report', { exact: true })).toBeVisible()
  await expect(admin.getByText('pending.test-report', { exact: true })).toBeVisible()
  expect(requests).not.toContain('/api/v1/dkim-domains')
  expect(requests).not.toContain('/api/v1/onboardings')
})
