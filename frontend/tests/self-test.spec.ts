import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import SelfTest from '../src/pages/tools/SelfTest.vue'
import { apiFetch } from '../src/services/http'

function report() {
  return {
    data: {
      verdict: 'warnings',
      generated_at: '2026-12-24T04:00:00Z',
      duration_ms: 1234,
      counts: { pass: 2, warn: 1, fail: 0, unknown: 1 },
      groups: [
        {
          category: 'dns',
          results: [
            { category: 'dns', target_label: 'mta1.example.com', check_name: 'ehlo_a', status: 'pass', observed: '203.0.113.11' },
            { category: 'dns', target_label: 'mta1.example.com', check_name: 'mx', status: 'unknown', observed: 'timed out', hint: 'retry' },
          ],
        },
        { category: 'dkim', results: [], empty_reason: 'nothing to check' },
        { category: 'spf', results: [], empty_reason: 'nothing to check' },
        { category: 'tls', results: [], empty_reason: 'nothing to check' },
      ],
    },
  }
}

describe('SelfTest page', () => {
  beforeEach(() => vi.clearAllMocks())

  it('starts idle with an enabled run action and no report', () => {
    const wrapper = mount(SelfTest)
    const btn = wrapper.find('button')
    expect(btn.text()).toContain('Run self test')
    expect(btn.attributes('disabled')).toBeUndefined()
    expect(wrapper.text()).not.toContain('Healthy')
  })

  it('renders the full report with verdict, counts, unknown results and empty categories', async () => {
    vi.mocked(apiFetch).mockResolvedValue(report())
    const wrapper = mount(SelfTest)

    await wrapper.find('button').trigger('click')
    await flushPromises()

    expect(apiFetch).toHaveBeenCalledWith('/tools/self-test', { method: 'POST' })
    const text = wrapper.text()
    expect(text).toContain('Warnings')
    expect(text).toContain('mta1.example.com')
    expect(text).toContain('ehlo_a')
    expect(text).toContain('mx') // the unknown check still renders
    expect(text).toContain('nothing to check') // empty DKIM/SPF/TLS categories
    expect(text).toContain('1234 ms')
    expect(text).toContain("DNS answers from this node's resolver")
  })

  it('names the DNS servers that were asked', async () => {
    vi.mocked(apiFetch).mockResolvedValue({ ...report(), dns_servers: ['1.1.1.1:53', '8.8.8.8:53'] })
    const wrapper = mount(SelfTest)

    await wrapper.find('button').trigger('click')
    await flushPromises()

    expect(wrapper.text()).toContain('DNS answers from 1.1.1.1:53, 8.8.8.8:53')
  })

  it('disables the action while a run is in flight (no duplicate runs)', async () => {
    let resolve: (v: unknown) => void = () => undefined
    vi.mocked(apiFetch).mockReturnValue(new Promise((r) => (resolve = r)) as never)
    const wrapper = mount(SelfTest)

    await wrapper.find('button').trigger('click')
    await flushPromises()
    expect(wrapper.find('button').attributes('disabled')).toBeDefined()
    expect(wrapper.find('button').text()).toContain('Running')

    resolve(report())
    await flushPromises()
    expect(wrapper.find('button').attributes('disabled')).toBeUndefined()
  })
})
