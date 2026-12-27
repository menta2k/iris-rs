import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, RouterLinkStub } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Dashboard from '../src/pages/Dashboard.vue'
import Workers from '../src/pages/operations/Workers.vue'
import type { Processing } from '../src/services/observe'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const worker = {
  node_id: 'n1',
  worker: 'log-stream',
  state: 'running',
  stalled: false,
  heartbeat_at: new Date().toISOString(),
  last_success_at: null,
  restarts: 0,
  last_error: null,
  started_at: new Date().toISOString(),
}
const healthy: Processing = {
  workers: [worker],
  streams: [
    { stream: 'iris.mail.events', waiting: null, unacknowledged: 3, oldest_age_secs: 300, dead_lettered: 0 },
  ],
  streams_error: null,
  healthy: true,
}

function reply(processing: Processing): void {
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if (path === '/workers') return { data: processing }
    if (path.startsWith('/worker-errors?')) return { data: [], meta: {} }
    if (path === '/dashboard/summary') {
      return {
        data: { total_messages: 0, bounces: 0, suppressions: 0, probes: 0, workers_healthy: processing.healthy },
      }
    }
    throw new Error('not available')
  })
}

beforeEach(() => {
  setActivePinia(createPinia())
  vi.clearAllMocks()
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
})
afterEach(() => vi.useRealTimers())

describe('Workers page', () => {
  it('shows workers and streams, and follows changes', async () => {
    reply(healthy)
    const wrapper = mount(Workers)
    await flushPromises()
    expect(wrapper.text()).toContain('Processing is healthy')
    expect(wrapper.get('[data-table="workers"] tbody').text()).toContain('running')
    const streams = wrapper.get('[data-table="streams"] tbody').text()
    expect(streams).toContain('unknown')
    expect(streams).toContain('5 min')

    reply({
      ...healthy,
      healthy: false,
      streams: [],
      streams_error: 'redis: refused',
      workers: [
        { ...worker, state: 'waiting', last_error: 'redis: refused', restarts: 4 },
        { ...worker, node_id: 'n2', stalled: true },
        { ...worker, node_id: 'n3', last_error: 'old' },
      ],
    })
    await vi.advanceTimersByTimeAsync(10_000)
    await flushPromises()
    expect(wrapper.text()).toContain('Processing needs attention')
    const rows = wrapper.findAll('[data-table="workers"] tbody tr').map((r) => r.text())
    expect(rows[0]).toContain('waiting')
    expect(rows[0]).toContain('redis: refused')
    expect(rows[1]).toContain('stalled')
    expect(rows[1]).not.toContain('running')
    expect(rows[2]).toContain('Recovered from: old')
    expect(wrapper.text()).toContain('The event store cannot be read: redis: refused')
    wrapper.unmount()
  })
})

describe('Dashboard worker warning', () => {
  async function warning(processing: Processing, permissions: string[]) {
    reply(processing)
    useAuthStore().user = { id: 'u', email: 'o@b.c', roles: [], permissions }
    const wrapper = mount(Dashboard, {
      global: { stubs: { RouterLink: RouterLinkStub, DashboardStats: true } },
    })
    await flushPromises()
    return wrapper.find('.worker-warning')
  }

  it('links to the page only when something is wrong', async () => {
    expect((await warning(healthy, ['*'])).exists()).toBe(false)
    const shown = await warning({ ...healthy, healthy: false }, ['*'])
    expect(shown.getComponent(RouterLinkStub).props('to')).toBe('/operations/workers')
  })

  it('has no link for users who may not open it', async () => {
    const shown = await warning({ ...healthy, healthy: false }, ['dashboard:read'])
    expect(shown.exists()).toBe(true)
    expect(shown.findComponent(RouterLinkStub).exists()).toBe(false)
  })
})
