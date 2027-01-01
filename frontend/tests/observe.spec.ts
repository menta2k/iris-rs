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

  it('offers the results and the failed attempts', async () => {
    vi.mocked(listMail).mockResolvedValue({ data: [], meta: { total: 0, page: 1, page_size: 50 } })
    const wrapper = mount(MailLogs)
    await flushPromises()

    const offered = wrapper.findAll('#event-types option').map((o) => o.text())
    expect(offered).toEqual(['Delivery', 'Bounce', 'TransientFailure', 'Rejection', 'Expiration', 'Reception', 'AdminRebind'])
    expect(wrapper.text()).toContain('each attempt the other server put off')
    expect(wrapper.text()).toContain('Record message details')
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

  it('counts events while paused and refreshes once on resume', async () => {
    vi.mocked(listMail).mockResolvedValue({ data: [], meta: { total: 0, page: 1, page_size: 50 } })
    const wrapper = mount(MailLogs)
    await flushPromises()
    const [event, state] = vi.mocked(streamEvents).mock.calls[0]
    state('live')
    await flushPromises()
    const button = wrapper.findAll('button').find(b => b.text() === 'Pause')!
    await button.trigger('click')
    event(record())
    event(record())
    await flushPromises()
    expect(wrapper.text()).toContain('2 new events')
    expect(listMail).toHaveBeenCalledOnce()
    await button.trigger('click')
    await flushPromises()
    expect(listMail).toHaveBeenCalledTimes(2)
    expect(wrapper.text()).not.toContain('2 new events')
    wrapper.unmount()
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

  it('does not use a half-typed filter for live updates', async () => {
    vi.mocked(listMail).mockResolvedValue({ data: [], meta: { total: 0, page: 1, page_size: 50 } })
    const wrapper = mount(MailLogs)
    await flushPromises()
    await wrapper.findAll('input')[1].setValue('gma')
    vi.mocked(streamEvents).mock.calls[0][0]({} as never)
    await vi.waitFor(() => expect(listMail).toHaveBeenCalledTimes(2))
    expect(listMail).toHaveBeenLastCalledWith(expect.objectContaining({ domain: undefined }))
    wrapper.unmount()
  })
})

it('coalesces recovery and mail hints, ignores stale loads and cancels pending work', async () => {
  vi.useFakeTimers()
  vi.clearAllMocks()
  const page = { data: [record()], meta: { total: 1, page: 1, page_size: 25 } }
  let finish!: (value: typeof page) => void
  vi.mocked(listMail).mockResolvedValue(page).mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  const wrapper = mount(MailLogs)
  try {
    const [event, state] = vi.mocked(streamEvents).mock.calls[0]
    await wrapper.findAll('input')[0].setValue('Bounce')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    finish({ ...page, data: [] })
    await flushPromises()
    expect(wrapper.text()).toContain('a@gmail.com')
    state('retrying')
    state('live')
    for (let i = 0; i < 50; i++) event({ topic: 'mail' })
    await vi.advanceTimersByTimeAsync(200)
    expect(listMail).toHaveBeenCalledTimes(3)
    expect(listMail).toHaveBeenLastCalledWith(expect.objectContaining({ kind: 'Bounce' }))
    event({ topic: 'mail' })
    wrapper.unmount()
    await vi.advanceTimersByTimeAsync(500)
    expect(listMail).toHaveBeenCalledTimes(3)
  } finally {
    vi.useRealTimers()
  }
})
