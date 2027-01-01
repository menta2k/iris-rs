import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import DmarcSummary from '../src/components/dmarc/DmarcSummary.vue'
import { ApiError, apiFetch } from '../src/services/http'
import { passLevel, passRate, reportCell, type DmarcStats } from '../src/services/dmarc'

const stats: DmarcStats = {
  total_messages: 200,
  dmarc_pass: 180,
  spf_pass: 120,
  dkim_pass: 196,
  dispositions: [
    { label: 'none', count: 180 },
    { label: 'reject', count: 20 },
  ],
  top_sources: [{ ip: '192.0.2.1', total: 180, pass: 180, fail: 0 }, { ip: '198.51.100.9', total: 20, pass: 0, fail: 20 }],
  domains: [{ name: 'example.test', messages: 200, pass: 180 }],
  reporters: [{ name: 'google.com', messages: 150, pass: 150 }, { name: 'yahoo.com', messages: 50, pass: 30 }],
  series: [{ name: '2026-01-01', messages: 120, pass: 100 }, { name: '2026-01-02', messages: 80, pass: 80 }],
}
let wrapper: VueWrapper
let router: Router
let answer: DmarcStats | Error

async function open(domain = ''): Promise<VueWrapper> {
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if (path.startsWith('/dmarc/domains')) return { data: [{ domain: 'example.test', reports: 3 }, { domain: 'other.test', reports: 1 }] }
    if (answer instanceof Error) throw answer
    return { data: answer }
  })
  router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/operations/dmarc', component: { template: '<i />' } }] })
  await router.push('/operations/dmarc')
  wrapper = mount(DmarcSummary, { props: { domain }, global: { plugins: [router] } })
  await flushPromises()
  return wrapper
}
const asked = (): string[] =>
  vi.mocked(apiFetch).mock.calls.map((c) => String(c[0])).filter((p) => p.startsWith('/dmarc/stats'))

afterEach(() => {
  wrapper?.unmount()
  vi.mocked(apiFetch).mockReset()
  answer = stats
})
answer = stats

describe('DMARC statistics', () => {
  it('shows how much passed, what receivers did, the days and who sent and reported', async () => {
    const text = (await open()).text()
    expect(wrapper.findAll('.tile strong').map((t) => t.text())).toEqual(['200', '90%', '60%', '98%'])
    expect(wrapper.findAll('.tile strong').map((t) => t.classes().join())).toEqual(['', 'low', 'bad', 'good'])
    expect(text).toContain('Accepted (none)')
    expect(text).toContain('Rejected')
    expect(wrapper.find('table[aria-label="Messages per day"]').text()).toContain('2026-01-01')
    expect(wrapper.find('table[aria-label="Largest sending addresses"]').text()).toContain('198.51.100.9')
    expect(wrapper.find('table[aria-label="By reporter"]').text()).toContain('yahoo.com')
    expect(asked()).toEqual(['/dmarc/stats'])
  })

  it('narrows by reporter and period, and resets', async () => {
    await open()
    await wrapper.find('table[aria-label="By reporter"] button').trigger('click')
    await flushPromises()
    await wrapper.findAll('select')[2].setValue('30')
    await flushPromises()
    expect(asked().slice(-2)).toEqual(['/dmarc/stats?reporter=google.com', '/dmarc/stats?reporter=google.com&days=30'])
    expect(wrapper.find('tr.chosen').text()).toContain('google.com')
    await wrapper.find('.filters button').trigger('click')
    await flushPromises()
    expect(asked().at(-1)).toBe('/dmarc/stats')
  })

  it('puts the chosen domain in the address, so that the list of reports follows', async () => {
    await open()
    expect(wrapper.findAll('select')[0].findAll('option').map((o) => o.text())).toEqual(['All domains', 'example.test', 'other.test'])
    await wrapper.findAll('select')[0].setValue('other.test')
    await flushPromises()
    expect(router.currentRoute.value.query.domain).toBe('other.test')
    await wrapper.setProps({ domain: 'other.test' })
    await flushPromises()
    expect(asked().at(-1)).toBe('/dmarc/stats?domain=other.test')
  })

  it('says so when nothing is reported or the numbers cannot be read', async () => {
    answer = { ...stats, total_messages: 0, dispositions: [], top_sources: [], domains: [], reporters: [], series: [] }
    expect((await open()).text()).toContain('No mail is reported yet')
    expect(wrapper.find('.tiles').exists()).toBe(false)
    wrapper.unmount()
    answer = new ApiError(500, 'INTERNAL', 'no database')
    expect((await open()).find('[role=alert]').text()).toContain('no database')
  })

  it('works out rates and the cells of the report list', () => {
    expect(passRate(1, 3)).toBe(33.3)
    expect(passRate(0, 0)).toBeNull()
    expect([passLevel(95), passLevel(85), passLevel(84.9), passLevel(null)]).toEqual(['good', 'low', 'bad', 'none'])
    const row = { date_begin: '2026-01-01T00:00:00+00:00', date_end: '2026-01-02T00:00:00+00:00', policy_p: 'quarantine', policy_pct: 50 }
    expect(reportCell(row, 'date_begin')).toBe('2026-01-01 → 2026-01-02')
    expect(reportCell(row, 'policy_p')).toBe('p=quarantine · 50%')
    expect(reportCell({ policy_p: 'reject', policy_pct: 100 }, 'policy_p')).toBe('p=reject')
    expect(reportCell({ date_begin: null, policy_p: null }, 'date_begin')).toBeUndefined()
    expect(reportCell(row, 'domain')).toBeUndefined()
    expect(reportCell({ received_at: '2026-01-02T03:04:05.123456+00:00' }, 'received_at')).toBe('2026-01-02 03:04')
  })
})
