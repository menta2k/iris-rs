// Spec 029: which routing rule a message matched.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount, RouterLinkStub } from '@vue/test-utils'

const route = vi.hoisted(() => ({ path: '/', query: {} as Record<string, string>, meta: {} }))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => route,
}))
vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'
import RoutingRuleStats from '../src/components/RoutingRuleStats.vue'
import MailLogs from '../src/pages/operations/MailLogs.vue'

const fetched = vi.mocked(apiFetch)
const global = { stubs: { RouterLink: RouterLinkStub, SavedFilters: true, MessageTimeline: true } }
const paths = () => fetched.mock.calls.map(([path]) => String(path))

beforeEach(() => {
  setActivePinia(createPinia())
  fetched.mockReset()
  route.query = {}
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['*'] }
  vi.stubGlobal('fetch', vi.fn(() => new Promise(() => undefined)))
})

describe('Routing rules on the dashboard', () => {
  const counts = { bounced: 1, expired: 0, deferred: 0, complained: 0, bounce_rate: 0.1, deferral_rate: null }
  const row = (rule: string) => ({ rule, delivered: 9, delivery_rate: 0.9, ...counts })

  it('shows each rule and leads to its mail', async () => {
    fetched.mockResolvedValue({ data: { rows: [row('News'), row('')], deferrals_since: null } })
    const wrapper = mount(RoutingRuleStats, { props: { hours: 24 }, global })
    await flushPromises()
    expect(wrapper.text()).toContain('News')
    expect(wrapper.text()).toContain('No rule matched')
    expect(wrapper.text()).toContain('not recorded')
    const queries = wrapper.findAll('td.name').map((cell) => cell.findComponent(RouterLinkStub).props('to').query)
    expect(queries).toEqual([
      { rule: 'News', hours: '24' },
      { no_rule: 'true', hours: '24' },
    ])
    await wrapper.setProps({ hours: 6 })
    await flushPromises()
    expect(paths().at(-1)).toBe('/analytics/routing-rules?hours=6')
  })

  it('says why it is empty, and what failed', async () => {
    fetched.mockResolvedValue({ data: { rows: [], deferrals_since: null } })
    const wrapper = mount(RoutingRuleStats, { props: { hours: 24 }, global })
    await flushPromises()
    expect(wrapper.text()).toContain('No mail with a known routing rule')
    fetched.mockRejectedValue(new Error('down'))
    await wrapper.setProps({ hours: 6 })
    await flushPromises()
    expect(wrapper.find('[role=alert]').text()).toBe('down')
  })
})

describe('Routing rules in Mail Logs', () => {
  const mail = (id: string, routing_rule: string | null) => ({
    id, kumo_id: id, type: 'Delivery', recipient: 'a@b.test', occurred_at: '2026-12-29T07:00:00Z', routing_rule,
  })

  it('shows the rule in the list and the details', async () => {
    fetched.mockResolvedValue({
      data: [mail('1', 'News'), mail('2', ''), mail('3', null)],
      meta: { total: 3, page: 1, page_size: 25 },
    })
    const wrapper = mount(MailLogs, { global })
    await flushPromises()
    const cells = wrapper.findAll('[data-label="Routing rule"]').map((c) => c.text())
    expect(cells).toEqual(['News', 'No rule matched', '—'])
    await wrapper.find('tbody tr').trigger('click')
    expect(wrapper.find('aside dl').text()).toContain('Routing ruleNews')
  })

  it('filters by what the dashboard links to', async () => {
    fetched.mockResolvedValue({ data: [], meta: { total: 0, page: 1, page_size: 25 } })
    route.query = { rule: 'News' }
    const named = mount(MailLogs, { global })
    await flushPromises()
    expect(paths().at(-1)).toContain('rule=News')
    expect(named.text()).toContain('Routing rule · News')
    route.query = { no_rule: 'true' }
    const none = mount(MailLogs, { global })
    await flushPromises()
    expect(paths().at(-1)).toContain('no_rule=true')
    expect(none.find('.chips').text()).toContain('No rule matched ×')
  })
})
