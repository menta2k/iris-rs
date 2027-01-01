import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Queues from '../src/pages/operations/Queues.vue'
import { ApiError, apiFetch } from '../src/services/http'
import { formatSpan, parseQueue, type NodeResult, type QueueRow } from '../src/services/queues'
import { useAuthStore } from '../src/stores/auth'
import { moveNote, type MoveOptions, type QueueMove } from '../src/services/queueMoves'
import { entryTitle, type MessageEntry } from '../src/services/messages'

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
const moved: QueueMove = {
  id: 'm1', source: 'bulk@x.test', target: 'warm', reason: 'deferred', created_by: 'a@b.c',
  created_at: '2026-01-01T00:00:00Z', finished_at: '2026-01-01T00:00:05Z', state: 'done',
  summary: '1200 of 1200 messages arrived in warm', found: 1200, arrived: 1200, unaccounted: 0,
  queues: [{ queue: 'bulk@x.test', found: 1200, arrived: 1200, unaccounted: 0, nodes: [] }],
}
let moves: QueueMove[]
let options: MoveOptions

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
  moves = []
  options = {
    source: 'bulk@x.test', provider: { key: 'yahoo', name: 'Yahoo and AOL' }, group: 'bulk', messages: 1200, blocked: null,
    queues: [{ queue: 'bulk@x.test', group: 'bulk', messages: 1200, movable: true, why_not: null }],
    targets: [
      { name: 'warm', kind: 'group', usable: true, why_not: null },
      { name: 'bulk', kind: 'group', usable: false, why_not: 'the mail already uses it' },
    ],
  }
  vi.mocked(apiFetch).mockReset()
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if (path.endsWith('/errors')) {
      return { data: recorded ? [{ response: '451 later', count: 3, last_at: '2026-01-01T00:00:00Z' }] : [], recorded }
    }
    if (path === '/queues/action') return { data: { summary: 'the summary', nodes: results } }
    if (path === '/queues/moves') return { data: moves }
    if (path.startsWith('/queues/move/options')) {
      const whole = path.includes('provider=')
      return { data: { ...options, queues: whole ? [...options.queues, { queue: 'bulk@y.test', group: 'bulk', messages: 5, movable: true, why_not: null }] : options.queues, messages: whole ? 1205 : 1200 } }
    }
    if (path === '/queues/move') return { data: moved }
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
    const lists = vi.mocked(apiFetch).mock.calls.map(([path]) => path).filter((path) => path.startsWith('/queues?'))
    expect(lists.at(-1)).toBe('/queues?page=1&page_size=50&search=bulk')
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

describe('moving waiting mail', () => {
  async function chooser(permissions?: string[]): Promise<void> {
    await openQueue(permissions)
    await press('Choose a group…')
  }

  it('shows what would move, asks, and reports what arrived', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true)
    await chooser()
    expect(wrapper.text()).toContain('1,200 messages in 1 queue would move')
    expect(wrapper.text()).toContain('bulk: the mail already uses it')
    const select = wrapper.findAll('select').find((s) => s.text().includes('Choose a group or VMTA'))!
    expect(select.findAll('option').map((o) => o.text())).toEqual(['Choose a group or VMTA', 'warm'])
    await select.setValue('warm')
    await wrapper.find('.move form').trigger('submit')
    await flushPromises()
    expect(sent()).toEqual([{ queue: 'bulk@x.test', target: 'warm', reason: undefined }])
    expect(wrapper.find('.move .outcome').text()).toContain('1200 of 1200 messages arrived in warm')
    expect(wrapper.find('.move .outcome').classes()).not.toContain('problem')
  })

  it('moves every queue of the provider when asked', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true)
    await chooser()
    await wrapper.find('.move input[type=checkbox]').setValue(true)
    await flushPromises()
    expect(wrapper.text()).toContain('1,205 messages in 2 queues would move')
    const select = wrapper.findAll('select').find((s) => s.text().includes('Choose a group or VMTA'))!
    await select.setValue('warm')
    await wrapper.find('.move form').trigger('submit')
    await flushPromises()
    expect(sent()).toEqual([{ provider: 'yahoo', target: 'warm', reason: undefined }])
  })

  it('shows nothing to confirm while the list for another source cannot be loaded', async () => {
    await chooser()
    vi.mocked(apiFetch).mockImplementation(async (path: string) => {
      if (path.startsWith('/queues/move/options')) throw new ApiError(500, 'INTERNAL', 'no answer')
      return { data: [], meta: { total: 0, messages: 0, page: 1, page_size: 50, nodes } }
    })
    await wrapper.find('.move input[type=checkbox]').setValue(true)
    await flushPromises()
    expect(wrapper.find('.move form').exists()).toBe(false)
    expect(wrapper.find('.move .error').text()).toContain('no answer')
    expect(sent()).toEqual([])
  })

  it('does not ask for a group when nothing can be moved, and says why', async () => {
    options = { ...options, blocked: 'the saved configuration is not applied yet' }
    await chooser()
    expect(wrapper.find('.move .notice').text()).toContain('not applied yet')
    expect(wrapper.find('.move button[type=submit]').exists()).toBe(false)
  })

  it('is not offered without the permission, and a move is not sent when declined', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(false)
    await chooser()
    const select = wrapper.findAll('select').find((s) => s.text().includes('Choose a group or VMTA'))!
    await select.setValue('warm')
    await wrapper.find('.move form').trigger('submit')
    await flushPromises()
    expect(sent()).toEqual([])
    wrapper.unmount()
    await openQueue(['queue:read'])
    expect(wrapper.find('.move').exists()).toBe(false)
  })

  it('lists recent moves and warns about messages that did not arrive', async () => {
    moves = [
      { ...moved, id: 'm2', state: 'incomplete', summary: '2 were not seen in the new queue' },
      moved,
    ]
    await open()
    expect(wrapper.find('.moves .warning').text()).toContain('2 were not seen')
    expect(wrapper.find('.moves summary').text()).toBe('Moved mail, last 24 hours (2)')
    expect(wrapper.find('.moves table').text()).toContain('Check needed')
  })

  it('reads the note that KumoMTA keeps with a moved message', () => {
    const note = 'Rebound from cold@x.test: iris-move:3f2b8c1e-0000-4000-8000-000000000001 from cold to warm: deferred'
    expect(moveNote(note)).toBe('Moved from cold to warm: deferred')
    expect(moveNote(note.replace(': deferred', ''))).toBe('Moved from cold to warm')
    expect(moveNote('retried in Iris')).toBeNull()
    expect(moveNote(null)).toBeNull()
    const entry = { kind: 'event', type: 'AdminRebind', response: note, attempt: 0 } as unknown as MessageEntry
    expect(entryTitle(entry)).toBe('Moved by an administrator')
    expect(entryTitle({ ...entry, response: 'retried in Iris' })).toBe('Requeued by an administrator')
  })
})

