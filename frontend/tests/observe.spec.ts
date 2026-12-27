import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'

vi.mock('../src/services/observe', () => ({
  listMail: vi.fn(),
  listWorkerErrors: vi.fn(),
  streamEvents: vi.fn(() => () => undefined),
}))

// MailLogs reads route.query for drill-down filters; mounted without a real
// router here, so provide a minimal empty-query route.
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/operations/mail-logs', query: {} }),
}))

vi.mock('../src/services/messages', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/messages')>()),
  getTimeline: vi.fn(() => new Promise(() => undefined)),
}))

import MailLogs from '../src/pages/operations/MailLogs.vue'
import { listMail, streamEvents } from '../src/services/observe'
import type { MailRecord } from '../src/services/observe'

const record = (over: Partial<MailRecord> = {}): MailRecord => ({
  id: 'r1',
  kumo_id: 'k1',
  type: 'Delivery',
  recipient: 'a@gmail.com',
  sender: 's@example.com',
  domain: 'gmail.com',
  mailclass: null,
  classification: null,
  egress_source: 'vmta-1',
  diagnostic: null,
  response: '250 OK',
  next_attempt: null,
  occurred_at: '2026-01-02T03:04:05Z',
  ...over,
})

describe('MailLogs page', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('renders records and opens a detail drawer on row click', async () => {
    vi.mocked(listMail).mockResolvedValue({
      data: [record(), record({ id: 'r2', kumo_id: 'k2', type: 'Bounce', response: '550 no' })],
      meta: { total: 2, page: 1, page_size: 50 },
    })

    const wrapper = mount(MailLogs)
    await flushPromises()

    expect(wrapper.text()).toContain('a@gmail.com')
    expect(wrapper.text()).toContain('Bounce')
    // live stream subscribed on mount
    expect(streamEvents).toHaveBeenCalledOnce()

    await wrapper.findAll('tr.row')[0].trigger('click')
    expect(wrapper.find('.drawer').exists()).toBe(true)
    expect(wrapper.find('.drawer').text()).toContain('k1')
  })

  it('applies filters through the service', async () => {
    vi.mocked(listMail).mockResolvedValue({ data: [], meta: { total: 0, page: 1, page_size: 50 } })
    const wrapper = mount(MailLogs)
    await flushPromises()

    await wrapper.findAll('input')[0].setValue('Bounce')
    await wrapper.find('form').trigger('submit')
    await flushPromises()

    expect(listMail).toHaveBeenLastCalledWith(
      expect.objectContaining({ kind: 'Bounce' }),
    )
  })
})
