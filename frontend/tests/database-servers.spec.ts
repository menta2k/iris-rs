// Spec 032 — the primary database and its standby on the dashboard.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import DatabaseServers from '../src/components/DatabaseServers.vue'
import { apiFetch } from '../src/services/http'

const server = (address: string, role: string, level: string, detail: string, advice = '') => ({
  address, role, level, detail, advice, behind_secs: null, behind_bytes: null,
})

describe('DatabaseServers', () => {
  beforeEach(() => vi.clearAllMocks())

  it('shows both servers, and what to do about a problem', async () => {
    vi.mocked(apiFetch).mockResolvedValue({
      data: [
        server('a:5432', 'outdated', 'warning', 'Iris ignores it', 'Run `sudo iris database rejoin` on this server.'),
        server('b:5432', 'primary', 'ok', 'Iris uses it'),
      ],
    })
    const wrapper = mount(DatabaseServers, { props: { version: 1 } })
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/cluster/database')
    const rows = wrapper.findAll('tbody tr').map((r) => r.text())
    expect(rows[0]).toMatch(/a:5432.*Outdated.*check.*Iris ignores it/s)
    expect(rows[1]).toMatch(/b:5432.*Primary.*works/s)
    expect(wrapper.get('code').text()).toBe('sudo iris database rejoin')
    await wrapper.setProps({ version: 2 })
    expect(apiFetch).toHaveBeenCalledTimes(2)
  })

  it('shows nothing with one server, and tells errors', async () => {
    vi.mocked(apiFetch).mockResolvedValue({ data: [] })
    const wrapper = mount(DatabaseServers, { props: { version: 1 } })
    await flushPromises()
    expect(wrapper.find('section').exists()).toBe(false)
    vi.mocked(apiFetch).mockRejectedValue(new Error('x'))
    await wrapper.setProps({ version: 2 })
    await flushPromises()
    expect(wrapper.get('[role=alert]').text()).toContain('could not be loaded')
  })
})
