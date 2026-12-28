// Spec 021 — routes between nodes on Cluster Health.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import ProxyRoutes from '../src/components/ProxyRoutes.vue'
import { apiFetch } from '../src/services/http'

const route = (n: number, more: Record<string, unknown> = {}) => ({
  node_id: 'n2', ip: `192.0.2.${n}`, owner_node: 'n1', endpoint: '10.0.0.1:5000', state: 'works',
  level: 'ok', detail: 'the proxy can send from it', advice: '', checked_at: '2026-12-28T00:00:00Z', ...more,
})
const missing = {
  node_id: 'n1', owner_node: 'n2', endpoint: null, state: 'no_proxy', level: 'failed',
  detail: 'n2 has no proxy endpoint', advice: 'Run `sudo iris proxy install` on n2.', checked_at: null,
}

describe('ProxyRoutes', () => {
  beforeEach(() => vi.clearAllMocks())

  it('shows problems first and equal results once', async () => {
    const good = [1, 2, 3, 4, 5, 6].map((n) => route(n))
    vi.mocked(apiFetch).mockResolvedValue({ data: [...good, route(9, missing)] })
    const wrapper = mount(ProxyRoutes, { props: { endpoints: 'a' } })
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/cluster/proxy-routes')
    const rows = wrapper.findAll('tbody tr').map((r) => r.text())
    expect(rows).toHaveLength(2)
    expect(rows[0]).toContain('n2 (no proxy)')
    expect(rows[0]).toContain('iris proxy install')
    expect(rows[1]).toContain('192.0.2.5 and 1 more')
    expect(rows[1]).toContain('proxy of n1, 10.0.0.1:5000')

    await wrapper.setProps({ endpoints: 'b' })
    expect(apiFetch).toHaveBeenCalledTimes(2)
  })

  it('says when the routes cannot be loaded', async () => {
    vi.mocked(apiFetch).mockRejectedValue(new Error('x'))
    const wrapper = mount(ProxyRoutes, { props: { endpoints: '' } })
    await flushPromises()
    expect(wrapper.get('[role=alert]').text()).toContain('could not be loaded')
  })
})
