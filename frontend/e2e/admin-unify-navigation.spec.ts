import { test, expect } from './admin-helper'

test('legacy mail logs retain their query and tab inside Messages', async ({ admin }) => {
  await admin.goto('/operations/mail-logs?kind=Bounce')
  await expect(admin.getByRole('navigation', { name: 'Messages views' }).getByRole('link', { name: 'Live events' })).toHaveAttribute('aria-current', 'page')
  await expect(admin).toHaveURL(/kind=Bounce/)
  await admin.getByRole('navigation', { name: 'Messages views' }).getByRole('link', { name: 'Search', exact: true }).click()
  await expect(admin).toHaveURL(/\/operations\/messages$/)
  await expect(admin.getByRole('navigation', { name: 'Messages views' }).getByRole('link', { name: 'Search', exact: true })).toHaveAttribute('aria-current', 'page')
  await admin.goBack()
  await expect(admin).toHaveURL(/mail-logs\?kind=Bounce/)
})

test('direct access hides a restricted view before its API request', async ({ admin }) => {
  await admin.route('**/api/v1/auth/me', route => route.fulfill({
    json: { id: 'restricted', email: 'settings@example.test', roles: [], permissions: ['settings:read'] },
  }))
  const requests: string[] = []
  admin.on('request', request => { if (new URL(request.url()).pathname === '/api/v1/mail-records') requests.push(request.url()) })
  await admin.goto('/operations/mail-logs')
  await expect(admin.getByRole('heading', { name: 'Access denied' })).toBeVisible()
  expect(requests).toEqual([])
  await admin.goto('/operations/notifications')
  await expect(admin.getByRole('heading', { name: 'Notifications' })).toBeVisible()
})

test('keyboard search opens a legacy alias on a narrow screen', async ({ admin }) => {
  await admin.setViewportSize({ width: 320, height: 760 })
  await admin.getByLabel('Toggle navigation menu').press('Enter')
  const search = admin.getByRole('searchbox', { name: 'Search navigation' })
  await search.fill('Password, MFA')
  await admin.getByRole('navigation', { name: 'Primary' }).getByRole('link', { name: /My account/ }).press('Enter')
  await expect(admin).toHaveURL(/\/security\/mfa$/)
  const tabs = admin.getByRole('navigation', { name: 'My account views' })
  await tabs.getByRole('link', { name: 'Permissions', exact: true }).press('Enter')
  await expect(admin).toHaveURL(/view=permissions/)
  await expect(tabs.getByRole('link', { name: 'Permissions', exact: true })).toHaveAttribute('aria-current', 'page')
  expect(await admin.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
})

test('returns from an incident and restores its filtered page and focused link', async ({ admin }) => {
  const started = '2026-12-30T12:00:00Z'
  const incident = {
    id: 43, rule_id: 'fixture', rule: 'Queue age', severity: 'critical', state: 'open',
    subject: 'navigation.test', summary: 'Navigation fixture', started_at: started,
    events: [], context: [{ kind: 'config_version', version: 142, at: started, text: 'Applied v142' }],
  }
  await admin.route('**/api/v1/alerts/incidents**', route => {
    const url = new URL(route.request().url())
    const data = url.pathname.endsWith('/43') ? incident : [incident]
    return route.fulfill({ json: { data, meta: { total: 100 } } })
  })
  await admin.route('**/api/v1/kumo-config/versions?**', route =>
    route.fulfill({ json: { data: [], meta: { total: 0 } } }))
  await admin.route('**/api/v1/kumo-config/diff?**', route =>
    route.fulfill({ status: 404, json: { error: { code: 'NOT_FOUND', message: 'Configuration version unavailable.' } } }))
  await admin.goto('/operations/alerts?state=open&severity=critical&page=2')
  await expect(admin.getByLabel('Severity')).toHaveValue('critical')
  const link = admin.getByRole('link', { name: 'Queue age: navigation.test' })
  await link.press('Enter')
  await expect(admin).toHaveURL(/alerts\/43$/)
  const version = admin.getByRole('link', { name: 'See its changes' })
  await admin.getByLabel('Note').fill('Unsaved navigation test')
  await version.press('Enter')
  await admin.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()
  await expect(admin).toHaveURL(/alerts\/43$/)
  await expect(admin.getByLabel('Note')).toHaveValue('Unsaved navigation test')
  await admin.getByLabel('Note').fill('')
  await version.press('Enter')
  await expect(admin).toHaveURL(/version=142/)
  await expect(admin.getByRole('alert')).toHaveText('Configuration version unavailable.')
  await admin.goBack()
  await expect(version).toBeFocused()
  await admin.goBack()
  await expect(admin.getByLabel('Severity')).toHaveValue('critical')
  await expect(admin).toHaveURL(/page=2/)
  await expect(link).toBeFocused()
})

test('all 24 destinations are reachable by keyboard at 320 and 1440 pixels', async ({ admin }) => {
  for (const width of [1440, 320]) {
    await admin.setViewportSize({ width, height: 800 })
    if (width === 320) await admin.getByLabel('Toggle navigation menu').press('Enter')
    const navigation = admin.getByRole('navigation', { name: 'Primary' })
    for (const section of ['Monitor', 'Deliverability', 'Mail flow', 'Operations', 'Administration']) {
      const button = navigation.getByRole('button', { name: section, exact: true })
      if (await button.getAttribute('aria-expanded') === 'false') await button.press('Enter')
    }
    await expect(navigation.getByRole('link')).toHaveCount(24)
    await navigation.getByRole('searchbox').focus()
    const seen = new Set<string>()
    for (let step = 0; step < 29; step++) {
      await admin.keyboard.press('Tab')
      const href = await admin.evaluate(() => {
        const active = document.activeElement
        return active instanceof HTMLAnchorElement && active.closest('nav[aria-label="Primary"]') ? active.href : null
      })
      if (href) seen.add(href)
    }
    expect(seen.size).toBe(24)
  }
})
