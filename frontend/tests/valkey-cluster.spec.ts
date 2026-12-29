// Spec 034 — the Valkey cluster on Cluster Health.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import ValkeyCluster from '../src/components/ValkeyCluster.vue'
import { apiFetch } from '../src/services/http'

describe('ValkeyCluster', () => {
  beforeEach(() => vi.clearAllMocks())

  it('shows the members and whether the cluster would survive a loss', async () => {
    vi.mocked(apiFetch).mockResolvedValue({
      data: [
        { address: 'a:7379', role: 'main', copy_of: null, level: 'ok', detail: 'holds 33% of the data', advice: '' },
        { address: 'b:7379', role: 'copy', copy_of: 'c:7380', level: 'warning', detail: 'not reached', advice: 'Check it.' },
      ],
      state: { level: 'warning', detail: 'c has more than one', advice: 'Iris moves one of them by itself.' },
    })
    const wrapper = mount(ValkeyCluster, { props: { version: 1 } })
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/cluster/valkey')
    expect(wrapper.get('.whole').text()).toMatch(/check.*c has more than one.*by itself/s)
    const rows = wrapper.findAll('tbody tr').map((r) => r.text())
    expect(rows[0]).toMatch(/a:7379.*Main.*works.*33%/s)
    expect(rows[1]).toMatch(/b:7379.*Copy of c:7380.*check.*not reached.*Check it/s)
    await wrapper.setProps({ version: 2 })
    expect(apiFetch).toHaveBeenCalledTimes(2)
  })

  it('shows nothing with a single Valkey, and tells errors', async () => {
    vi.mocked(apiFetch).mockResolvedValue({ data: [], state: null })
    const wrapper = mount(ValkeyCluster, { props: { version: 1 } })
    await flushPromises()
    expect(wrapper.find('section').exists()).toBe(false)
    vi.mocked(apiFetch).mockRejectedValue(new Error('x'))
    await wrapper.setProps({ version: 2 })
    await flushPromises()
    expect(wrapper.get('[role=alert]').text()).toContain('could not be loaded')
  })
})
