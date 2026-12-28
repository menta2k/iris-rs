// Spec 022 — KumoMTA, rspamd and kumo-proxy of every node on the dashboard.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import NodeServices from '../src/components/NodeServices.vue'
import { apiFetch } from '../src/services/http'

const service = (name: string, level: string | null, detail = 'it answers', advice = '') => ({
  service: name, level, detail, advice,
})

describe('NodeServices', () => {
  beforeEach(() => vi.clearAllMocks())

  it('shows every node, and what to do about problems', async () => {
    vi.mocked(apiFetch).mockResolvedValue({
      data: [
        { node_id: 'n1', checked_at: 'x', services: [service('kumomta', 'ok'), service('rspamd', null, 'off'), service('kumo_proxy', 'ok')] },
        { node_id: 'n2', checked_at: 'x', services: [service('kumomta', 'failed', 'KumoMTA is not installed', 'install the package `kumomta`'), service('kumo_proxy', null)] },
      ],
    })
    const wrapper = mount(NodeServices, { props: { version: 1 } })
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/cluster/services')
    expect(wrapper.findAll('thead th').map((h) => h.text())).toEqual(['Node', 'KumoMTA', 'rspamd', 'kumo-proxy'])
    const rows = wrapper.findAll('tbody tr').map((r) => r.text())
    expect(rows).toHaveLength(2)
    expect(rows[0]).toMatch(/n1.*works.*not used.*works/)
    expect(rows[1]).toMatch(/n2.*fails.*unknown.*not used/)
    const problem = wrapper.get('.problems li')
    expect(problem.text()).toMatch(/n2, KumoMTA: KumoMTA is not installed\.\s+Install the package\s*kumomta\s*\.$/)
    expect(problem.get('code').text()).toBe('kumomta')

    await wrapper.setProps({ version: 2 })
    expect(apiFetch).toHaveBeenCalledTimes(2)
  })

  it('has no proxy without a cluster, and tells errors', async () => {
    vi.mocked(apiFetch).mockResolvedValue({ data: [{ node_id: 'local', checked_at: 'x', services: [service('kumomta', 'ok')] }] })
    const wrapper = mount(NodeServices, { props: { version: 1 } })
    await flushPromises()
    expect(wrapper.text()).toContain('This server')
    expect(wrapper.text()).not.toContain('kumo-proxy')
    vi.mocked(apiFetch).mockRejectedValue(new Error('x'))
    await wrapper.setProps({ version: 2 })
    await flushPromises()
    expect(wrapper.get('[role=alert]').text()).toContain('could not be loaded')
  })
})
