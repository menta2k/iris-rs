import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
const query: Record<string, string> = {}
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/operations/messages', query }),
}))

import MessageEventsCost from '../src/components/MessageEventsCost.vue'
import Messages from '../src/pages/operations/Messages.vue'
import { apiFetch } from '../src/services/http'
import { formatBytes } from '../src/services/messages'

const message = {
  message_id: 'm/1',
  sender: 'news@our.test',
  recipient: 'anna@example.com',
  domain: 'example.com',
  status: 'Delivery',
  last_event_at: '2026-12-27T10:00:00Z',
  attempts: 2,
  response: '250 ok',
  egress_source: 'vmta-1',
}
const entry = {
  at: '2026-12-27T10:00:00.123Z',
  kind: 'attempt',
  type: 'TransientFailure',
  attempt: 1,
  response: '451 try later',
  egress_source: 'vmta-1',
  peer: 'mx.example.com',
  node: null,
}

let recorded = false
let hasMore = false

const open = (): VueWrapper =>
  mount(Messages, {
    global: { stubs: { RouterLink: { template: '<a><slot /></a>' } }, directives: { focusTrap: {} } },
  })

async function search(wrapper: VueWrapper, recipient: string): Promise<void> {
  await wrapper.findAll('input')[0].setValue(recipient)
  await wrapper.find('form').trigger('submit')
  await flushPromises()
}

describe('Message search', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
    recorded = false
    hasMore = false
    delete query.recipient
    vi.mocked(apiFetch).mockImplementation(async (path: string) => {
      if (path.startsWith('/messages?')) {
        const page = Number(new URLSearchParams(path.split('?')[1]).get('page'))
        return {
          data: [message],
          meta: { page, page_size: 50, has_more: hasMore, truncated: false },
        }
      }
      return {
        data: {
          message,
          events: [entry, { ...entry, kind: 'result', type: 'Delivery', attempt: 2 }],
          details_recorded: recorded,
        },
      }
    })
  })

  it('finds a message and shows what happened to it', async () => {
    const wrapper = open()
    await search(wrapper, 'anna@example.com')
    const [path] = vi.mocked(apiFetch).mock.calls[0]
    expect(path).toContain('recipient=anna%40example.com')
    expect(path).not.toContain('sender=')
    expect(wrapper.text()).toContain('Delivered')

    await wrapper.get('button.link').trigger('click')
    await flushPromises()
    expect(apiFetch).toHaveBeenLastCalledWith('/messages/m%2F1')
    const steps = wrapper.findAll('ol li').map((li) => li.text())
    expect(steps[0]).toContain('Attempt failed (attempt 1)')
    expect(steps[0]).toContain('451 try later')
    expect(steps[1]).toContain('Delivered (attempt 2)')
    expect(wrapper.get('.drawer').text()).toContain('failed attempts are not recorded')
  })

  it('does not mention the setting when details are recorded', async () => {
    recorded = true
    const wrapper = open()
    await search(wrapper, 'anna@example.com')
    await wrapper.get('button.link').trigger('click')
    await flushPromises()
    expect(wrapper.get('.drawer').text()).not.toContain('not recorded')
  })

  it('keeps the search while paging', async () => {
    hasMore = true
    const wrapper = open()
    await search(wrapper, 'anna@example.com')
    await wrapper.findAll('input')[0].setValue('another@example.com')
    await wrapper.findAll('button').find((b) => b.text() === 'Older')!.trigger('click')
    await flushPromises()
    const path = vi.mocked(apiFetch).mock.lastCall![0]
    expect(path).toContain('anna%40example.com')
    expect(path).toContain('page=2')
  })

  it('searches at once when opened with an address', async () => {
    query.recipient = 'anna@example.com'
    const wrapper = open()
    await flushPromises()
    expect(wrapper.text()).toContain('Delivered')
  })

  it('shows why a search was refused', async () => {
    vi.mocked(apiFetch).mockRejectedValue(new Error('enter a recipient'))
    const wrapper = open()
    await search(wrapper, '')
    expect(wrapper.get('[role="alert"]').text()).toBe('enter a recipient')
  })
})

describe('Cost of message details', () => {
  const show = async (over: object): Promise<string> => {
    vi.mocked(apiFetch).mockResolvedValue({
      data: {
        messages_per_day: 100_000,
        bytes_per_event: 900,
        bytes_per_day_min: 90_000_000,
        bytes_per_day_max: 270_000_000,
        retention_days: 30,
        current_bytes: 0,
        ...over,
      },
    })
    const wrapper = mount(MessageEventsCost)
    await flushPromises()
    return wrapper.text()
  }

  it('is stated per day and in total', async () => {
    const text = await show({})
    expect(text).toContain('90 MB to 270 MB a day')
    expect(text).toContain('2.7 GB to 8.1 GB in total')
    expect(await show({ retention_days: null })).toContain('never deleted')
    expect(await show({ messages_per_day: 0 })).toContain('cannot be estimated')
  })

  it('uses readable units', () => {
    expect([0, 999, 1500, 2_000_000_000].map(formatBytes)).toEqual(['0 B', '999 B', '1.5 KB', '2.0 GB'])
  })
})
