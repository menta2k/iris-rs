import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/providers', query: {} }),
}))

import Providers from '../src/pages/Providers.vue'
import { course, formatRate, type TimelinePoint } from '../src/services/analytics'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const row = {
  delivered: 90,
  bounced: 10,
  expired: 0,
  deferred: 0,
  complained: 0,
  delivery_rate: 0.9,
  bounce_rate: 0.1,
  deferral_rate: null as number | null,
  complaint_rate: null,
  few: false,
}
let deferralsSince: string | null = null
const failing = new Set<string>()

async function open(permissions: string[]): Promise<VueWrapper> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const stubs = { RouterLink: { template: '<a><slot /></a>' } }
  const wrapper = mount(Providers, { global: { stubs } })
  await flushPromises()
  return wrapper
}
const asked = (): string[] => vi.mocked(apiFetch).mock.calls.map(([path]) => String(path))

beforeEach(() => {
  deferralsSince = null
  failing.clear()
  vi.mocked(apiFetch).mockReset()
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if ([...failing].some((f) => path.includes(f))) throw new Error('database is away')
    const table = { total: row, deferrals_since: deferralsSince, deferrals_partial: false, updated_at: null, counted_from: null }
    if (path.includes('/providers')) {
      const few = { ...row, provider: 'yahoo', name: 'Yahoo and AOL', few: true }
      return { data: { ...table, rows: [{ ...row, provider: 'google', name: 'Google' }, few] } }
    }
    if (path.includes('/sources')) return { data: { ...table, rows: [{ ...row, source: 'v1' }] } }
    if (path.includes('/reasons')) {
      return { data: [{ response: '550 no such user', kind: 'bounced', count: 7 }] }
    }
    return { data: [] }
  })
})

describe('providers', () => {
  it('shows rates and says what is not known', async () => {
    const wrapper = await open(['*'])
    const google = wrapper.findAll('tbody tr')[0].text()
    expect(google).toContain('Google')
    expect(google).toContain('90.0%')
    expect(google).toContain('not recorded')
    expect(google).toContain('no reports')
    expect(google).not.toContain('few messages')
    expect(wrapper.findAll('tbody tr')[1].text()).toContain('few messages')
    expect(wrapper.text()).toContain('Turn on message details')
    expect(wrapper.text()).toContain('550 no such user')
  })

  it('narrows everything below to the chosen provider and source', async () => {
    const wrapper = await open(['*'])
    vi.mocked(apiFetch).mockClear()
    await wrapper.findAll('button').find((b) => b.text() === 'Google')?.trigger('click')
    await flushPromises()
    expect(asked()).toContain('/analytics/sources?period=7d&provider=google')
    expect(wrapper.find('h3').text()).toBe('Google')
    await wrapper.findAll('button').find((b) => b.text() === 'v1')?.trigger('click')
    await flushPromises()
    expect(asked()).toContain('/analytics/reasons?period=7d&provider=google&source=v1')
    expect(wrapper.find('h3').text()).toBe('Google, sent by v1')
  })

  it('does not ask for answers without permission to read mail', async () => {
    const wrapper = await open(['dashboard:read'])
    expect(asked().some((path) => path.includes('reasons'))).toBe(false)
    expect(wrapper.text()).not.toContain('Most frequent answers')
  })

  it('shows failures and zero deferrals', async () => {
    deferralsSince = '2026-12-01T00:00:00Z'
    expect((await open(['*'])).text()).not.toContain('not recorded')
    failing.add('/timeline')
    expect((await open(['*'])).find('[role=alert]').text()).toBe('database is away')
  })
})

describe('choices', () => {
  it('drops a provider that is not listed any more', async () => {
    const wrapper = await open(['*'])
    await wrapper.findAll('button').find((b) => b.text() === 'Google')?.trigger('click')
    await flushPromises()
    const answer = vi.mocked(apiFetch).getMockImplementation()
    vi.mocked(apiFetch).mockImplementation(async (path: string, ...rest) => {
      const reply = (await answer?.(path, ...rest)) as { data: { rows: { provider?: string }[] } }
      if (!path.includes('/providers')) return reply
      return { data: { ...reply.data, rows: reply.data.rows.filter((r) => r.provider !== 'google') } }
    })
    await wrapper.find('select').setValue('24h')
    await flushPromises()
    expect(wrapper.find('h3').text()).toBe('All providers')
  })
})

describe('numbers', () => {
  it('never rounds a problem to zero', () => {
    expect(formatRate(0)).toBe('0.0%')
    expect(formatRate(0.0004)).toBe('<0.1%')
    expect(formatRate(0.9999)).toBe('>99.9%')
    expect(formatRate(1)).toBe('100.0%')
  })

  it('has a point for each day, also without mail', () => {
    const now = Date.parse('2026-12-27T15:30:00Z')
    const day = { ...row, expired: 0, at: '2026-12-26T00:00:00Z' } satisfies TimelinePoint
    const points = course([day], '7d', now)
    expect(points).toHaveLength(8)
    expect(points[6]).toMatchObject({ messages: 100, failed: 0.1 })
    expect(points[7]).toMatchObject({ messages: 0, failed: null })
    expect(course([], '24h', now)).toHaveLength(25)
  })
})
