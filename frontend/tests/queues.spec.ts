import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Queues from '../src/pages/operations/Queues.vue'
import { apiFetch } from '../src/services/http'
import { formatSpan, parseQueue, type NodeResult, type QueueRow } from '../src/services/queues'
import { useAuthStore } from '../src/stores/auth'

const queue: QueueRow = {
  name: 'bulk@x.test',
  messages: 1200,
  status: 'active',
  growth_1h: 200,
  oldest_at: null,
  next_attempt_at: null,
  suspension: null,
  nodes: [{ node_id: 'n1', messages: 1200, status: 'active' }],
}
const node = (node_id: string) => ({ node_id, seen_at: '2026-01-01T00:00:00Z', stale: false, error: null as string | null })
let rows: QueueRow[]
let nodes: ReturnType<typeof node>[]
let results: NodeResult[]
let recorded = true
let wrapper: VueWrapper

async function open(permissions = ['*']): Promise<VueWrapper> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const stubs = { RouterLink: { template: '<a><slot /></a>' } }
  wrapper = mount(Queues, { global: { stubs, directives: { focusTrap: {} } } })
  await flushPromises()
  return wrapper
}
async function openQueue(permissions?: string[]): Promise<VueWrapper> {
  await open(permissions)
  await wrapper.find('.link').trigger('click')
  await flushPromises()
  return wrapper
}
async function press(text: string): Promise<void> {
  await wrapper.findAll('button').find((b) => b.text() === text)?.trigger('click')
  await flushPromises()
}
const sent = (): unknown[] =>
  vi.mocked(apiFetch).mock.calls.filter(([, o]) => o?.method === 'POST').map(([, o]) => o?.body)

beforeEach(() => {
  rows = [queue]
  nodes = [node('n1'), node('n2')]
  results = [{ node_id: 'n1', state: 'done', result: 'suspended' }]
  recorded = true
  vi.mocked(apiFetch).mockReset()
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if (path.endsWith('/errors')) {
      return { data: recorded ? [{ response: '451 later', count: 3, last_at: '2026-01-01T00:00:00Z' }] : [], recorded }
    }
    if (path === '/queues/action') return { data: { summary: 'the summary', nodes: results } }
    return { data: rows, meta: { total: rows.length, messages: 1200, page: 1, page_size: 50, nodes } }
  })
})
afterEach(() => {
  wrapper?.unmount()
  vi.restoreAllMocks()
})

describe('queues', () => {
  it('lists them and tells which node has old numbers', async () => {
    nodes[1] = { ...node('n2'), stale: true, error: 'refused' }
    await open()
    expect(wrapper.text()).toContain('+200')
    expect(wrapper.find('.warning').text()).toContain('n2')
    expect(wrapper.find('.warning').text()).toContain('refused')
  })

  it('searches from the first page', async () => {
    await open()
    await wrapper.find('input[type=search]').setValue(' bulk ')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(vi.mocked(apiFetch).mock.lastCall?.[0]).toBe('/queues?page=1&page_size=50&search=bulk')
  })

  it('suspends until resumed unless a time is chosen', async () => {
    await openQueue()
    await press('Suspend')
    const [, duration] = wrapper.findAll('aside select')
    await duration?.setValue(3600)
    await wrapper.find('aside input').setValue('too fast')
    await press('Suspend')
    expect(sent()).toEqual([
      { action: 'suspend', queue: 'bulk@x.test' },
      { action: 'suspend', queue: 'bulk@x.test', duration_secs: 3600, reason: 'too fast' },
    ])
    expect(wrapper.find('.outcome').text()).toContain('the summary')
  })

  it('shows as a problem what a node did not do', async () => {
    results = [...results, { node_id: 'n2', state: 'expired', result: 'the node does not answer' }]
    await openQueue()
    await press('Retry now')
    const outcome = wrapper.find('.outcome')
    expect(outcome.attributes('role')).toBe('alert')
    expect(outcome.text()).toContain('n2: No answer (the node does not answer)')
  })

  it('bounces only after a confirmation', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await openQueue()
    await press('Bounce waiting mail')
    expect(sent()).toEqual([])
    expect(confirm.mock.calls[0]?.[0]).toContain('1,200 messages')
    confirm.mockReturnValue(true)
    await press('Bounce waiting mail')
    expect(sent()).toEqual([{ action: 'bounce', queue: 'bulk@x.test' }])
  })

  it('counts what is bounced on the chosen nodes', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    rows = [{ ...queue, messages: 5, nodes: [
      { node_id: 'n1', messages: 5, status: 'active' },
      { node_id: 'n2', messages: 7000, status: 'active' },
    ] }]
    await open()
    await wrapper.find('.filters select').setValue('n1')
    await flushPromises()
    await wrapper.find('.link').trigger('click')
    await press('Bounce waiting mail')
    expect(confirm.mock.lastCall?.[0]).toContain('5 messages waiting in bulk@x.test on n1?')
    await wrapper.find('aside select').setValue('')
    await press('Bounce waiting mail')
    expect(confirm.mock.lastCall?.[0]).toContain('7,005 messages waiting in bulk@x.test on all nodes?')
    rows = []
    await wrapper.find('.filters').trigger('submit')
    await flushPromises()
    await press('Bounce waiting mail')
    expect(confirm.mock.lastCall?.[0]).toContain('all mail waiting')
  })

  it('forgets a node that is gone', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true)
    nodes[1] = { ...node('n2'), stale: true }
    await open()
    await press('Forget this node')
    expect(vi.mocked(apiFetch)).toHaveBeenCalledWith('/queues/nodes/n2', { method: 'DELETE' })
  })

  it('shows why mail waits, or that it is not recorded', async () => {
    await openQueue()
    expect(wrapper.find('.answers').text()).toContain('451 later')
    wrapper.unmount()
    recorded = false
    await openQueue()
    expect(wrapper.text()).toContain('Failed attempts are not recorded')
  })

  it('offers no actions without the permission', async () => {
    await openQueue(['queue:read'])
    expect(wrapper.find('aside form').exists()).toBe(false)
    expect(vi.mocked(apiFetch).mock.calls.some(([p]) => String(p).endsWith('/errors'))).toBe(false)
  })
})

describe('names and times', () => {
  it('splits a name', () => {
    expect(parseQueue('c:t@d!r')).toEqual({ campaign: 'c', tenant: 't', domain: 'd', routing: 'r' })
    expect(parseQueue('x.test')).toMatchObject({ tenant: '', domain: 'x.test' })
    expect(parseQueue('t@d')).toMatchObject({ campaign: '', tenant: 't', domain: 'd' })
  })
  it('shortens a span', () => {
    const ago = (minutes: number): string => formatSpan(new Date(1e12 - minutes * 60_000).toISOString(), 1e12)
    expect([0, 5, 180, 4320].map(ago)).toEqual(['< 1 min', '5 min', '3 h', '3 d'])
  })
})
