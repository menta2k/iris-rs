import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import type { Component } from 'vue'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
const { vmta, id, revision } = vi.hoisted(() => ({
  vmta: '00000000-0000-4000-8000-000000000001',
  id: '00000000-0000-4000-8000-000000000002',
  revision: '2026-12-27T10:00:00Z',
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/', query: {}, params: { id: vmta } }),
}))

import SendingIp from '../src/pages/outbound/SendingIp.vue'
import SendingIps from '../src/pages/outbound/SendingIps.vue'
import Warmup from '../src/pages/outbound/Warmup.vue'
import { ApiError, apiFetch } from '../src/services/http'
import { eventName, parsePlan } from '../src/services/sendingIps'
import { useAuthStore } from '../src/stores/auth'

const limits = { max_bounce_rate: 0.05, max_deferral_rate: 0.2, max_complaint_rate: 0.001 }
const schedule = {
  id,
  updated_at: revision,
  vmta_id: vmta,
  vmta_name: 'new',
  ip: '192.0.2.1',
  plan: [50, 100, 200],
  auto_resume: false,
  status: 'active',
  stage: 1,
  stage_since: '2026-12-27T10:00:00Z' as string | null,
  daily_limit: 100,
  pause_reason: null as string | null,
  paused_by_iris: false,
  applied: true,
  waits_for: null as string | null,
  ...limits,
}
const counts = { delivered: 90, bounced: 10, expired: 0, deferred: 0, complained: 0 }
const rates = { delivery_rate: 0.9, bounce_rate: 0.1, deferral_rate: null, complaint_rate: null, few: false }
const address = {
  vmta_id: vmta,
  name: 'new',
  ip: '192.0.2.1',
  ehlo_domain: 'new.example.com',
  enabled: true,
  state: 'bad',
  reasons: ['It is on zen.example.'],
  limits,
  day: { ...counts, ...rates },
  lists_asked: true,
  listed_on: [{ zone: 'zen.example', since: '2026-12-27T10:00:00Z', detail: '127.0.0.2' }] as object[] | null,
  unknown_lists: ['other.example'] as string[] | null,
  reverse_dns: { status: 'wrong', name: null, detail: 'It has no name.' },
  checked_at: '2026-12-27T11:00:00Z' as string | null,
  warmup: { id, status: 'paused', stage: 1, days: 3, daily_limit: 100, pause_reason: 'It is on zen.example.' },
}
const event = { daily_limit: 100, at: '2026-12-27T10:00:00Z', kind: 'paused', stage: 1, detail: 'It is on zen.example.', actor: null }

let schedules: object[] = []
let addresses: object[] = []
const refuse = new Map<string, string>()

async function open(page: Component, permissions = ['vmta:read', 'vmta:write']): Promise<VueWrapper> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const wrapper = mount(page, {
    global: { stubs: { teleport: true, RouterLink: { template: '<a><slot /></a>' } }, directives: { focusTrap: {} } },
  })
  await flushPromises()
  return wrapper
}
const button = (w: VueWrapper, name: string) => w.findAll('button').find((b) => b.text() === name)
async function press(w: VueWrapper, name: string): Promise<void> {
  await button(w, name)!.trigger('click')
  await flushPromises()
}
const sentTo = (method: string): [string, unknown][] =>
  vi
    .mocked(apiFetch)
    .mock.calls.filter(([, o]) => o?.method === method)
    .map(([path, o]) => [path, o?.body])

beforeEach(() => {
  schedules = [schedule]
  addresses = [address]
  refuse.clear()
  vi.mocked(apiFetch).mockReset()
  vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { method?: string }) => {
    const endpoint = path.split('?')[0]
    const problem = refuse.get(endpoint)
    if (problem) throw new ApiError(409, 'CONFLICT', problem)
    if (path.endsWith('/plan')) return { data: { plan: [50, 500, 5000] } }
    if (endpoint.endsWith('/start')) return { data: {}, warnings: [{ code: 'NEEDS_APPLY', message: 'Apply it first.' }] }
    if (path.endsWith('/events')) return { data: [event] }
    if (path === '/warmup/stats') return { data: [{ id, sent_today: 42 }] }
    if (path === '/vmta-groups') return { data: [] }
    if (path === '/sending-ips') return { data: addresses }
    if (path.startsWith('/sending-ips/')) {
      return { data: { ...address, providers: [{ ...counts, ...rates, provider: 'google', name: 'Google' }], deferrals_since: null, events: [event] } }
    }
    return options?.method ? { data: {} } : { data: schedules }
  })
})

describe('warm-ups', () => {
  it('says how far each one is', async () => {
    const w = await open(Warmup)
    expect(w.text()).toContain('Day 2 of 3')
    expect(w.findAll('td.num').map((c) => c.text())).toEqual(['100', '42'])
    schedules = [
      { ...schedule, id: 'a', stage: 0, stage_since: null, applied: false, waits_for: 'apply' },
      { ...schedule, id: 'd', waits_for: 'shaping' },
      { ...schedule, id: 'e', status: 'paused', paused_by_iris: true, auto_resume: true },
      { ...schedule, id: 'b', status: 'draft', plan: [], vmta_id: null, vmta_name: null },
      { ...schedule, id: 'c', status: 'paused', pause_reason: 'It is on zen.example.' },
    ]
    const other = await open(Warmup)
    for (const text of ['Waits until the configuration is applied', 'Needs a plan', 'It is on zen.example.']) {
      expect(other.text()).toContain(text)
    }
    expect(other.text()).toContain('Limits are controlled by traffic shaping')
    expect(button(other, 'Keep paused')).toBeDefined()
    expect(button(other, 'Start')).toBeUndefined()
  })

  it('shows what to know after a start', async () => {
    schedules = [{ ...schedule, status: 'draft', stage: 0, stage_since: null }]
    const w = await open(Warmup)
    await press(w, 'Start')
    expect(sentTo('POST')).toEqual([[`/warmup-schedules/${id}/start?expected_updated_at=${encodeURIComponent(revision)}&expected_vmta_id=${vmta}`, undefined]])
    expect(w.find('[role=status]').text()).toBe('Apply it first.')
  })

  it('creates one from a proposed plan', async () => {
    schedules = []
    const w = await open(Warmup)
    await press(w, 'Add warm-up')
    await w.find('select').setValue(vmta)
    await press(w, 'Propose')
    expect(w.text()).toContain('a plan of 3 days')
    await w.find('form').trigger('submit')
    await flushPromises()
    const body = { vmta_id: vmta, plan: [50, 500, 5000], auto_resume: false, ...limits }
    expect(sentTo('POST')[1]).toEqual(['/warmup-schedules', body])
    expect(w.find('[role=dialog]').exists()).toBe(false)
  })

  it('keeps the form when something is wrong', async () => {
    refuse.set(`/warmup-schedules/${id}`, 'today must stay in the plan')
    const w = await open(Warmup)
    await press(w, 'Edit')
    expect(w.find('select').attributes('disabled')).toBeDefined()
    await w.find('textarea').setValue('50, many')
    await w.find('form').trigger('submit')
    expect(w.find('.drawer [role=alert]').text()).toContain('whole numbers')
    expect(sentTo('PATCH')).toEqual([])
    await w.find('textarea').setValue('50')
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('.drawer [role=alert]').text()).toBe('today must stay in the plan')
  })

  it('offers no changes to readers', async () => {
    const w = await open(Warmup, ['vmta:read'])
    expect(w.findAll('button').map((b) => b.text())).toEqual(['History'])
    await press(w, 'History')
    expect(w.find('.events').text()).toContain('Iris')
  })
})

describe('sending addresses', () => {
  it('gives the state with its reasons', async () => {
    const w = await open(SendingIps)
    for (const text of ['Bad', 'It is on zen.example.', '10.0%', 'Paused, day 2 of 3']) expect(w.text()).toContain(text)
    addresses = [{ ...address, listed_on: null, checked_at: null }]
    expect((await open(SendingIps)).text()).toContain('Not checked yet')
    addresses = [{ ...address, listed_on: null, lists_asked: false }]
    expect((await open(SendingIps)).text()).not.toContain('Not checked yet')
    addresses = [{ ...address, listed_on: [] }]
    expect((await open(SendingIps)).text()).toContain('Not known')
  })

  it('shows one address and checks it on request', async () => {
    const w = await open(SendingIp)
    for (const text of ['127.0.0.2', 'No answer from other.example', 'It has no name.', 'Google']) {
      expect(w.text()).toContain(text)
    }
    await press(w, 'Check now')
    expect(sentTo('POST')).toEqual([[`/sending-ips/${vmta}/check?period=7d`, undefined]])
    expect(button(await open(SendingIp, ['vmta:read']), 'Check now')).toBeUndefined()
  })
})

it('reads plans and names events', () => {
  expect(parsePlan('50, 100\n200;')).toEqual([50, 100, 200])
  expect(parsePlan('50, -1')).toBeNull()
  expect(eventName('next_day')).toBe('Next day began')
  expect(eventName('something_new')).toBe('something new')
})
