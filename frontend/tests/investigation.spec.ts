import { stringifyQuery, type RouteLocationRaw } from 'vue-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/operations/messages/m%2F1', params: { id: 'm/1' }, query: {} }),
}))

import Investigation from '../src/pages/operations/Investigation.vue'
import { apiFetch } from '../src/services/http'
import type { Investigation as Found } from '../src/services/investigation'
import { useAuthStore } from '../src/stores/auth'

const attempt = (number: number, result: 'deferred' | 'delivered', code: number) => ({
  number,
  at: `2027-01-02T10:0${number}:00Z`,
  peer: 'mx.example.net',
  vmta: 'vmta-3',
  source_address: '203.0.113.7',
  code,
  response: `${code} answer ${number}`,
  cause: result === 'deferred' ? 'temporary' : null,
  result,
})

function recorded(): Found {
  return {
    message: { id: 'm/1', recipient: 'anna@example.net', sender: 'news@example.com', state: 'delivered', finished: true },
    recording: { facts: true, facts_now: true },
    submission: { recorded: true, via: '10.0.0.5:587', by: 'app-mailer', client_address: '10.0.0.20', at: '2027-01-02T10:00:00Z' },
    routing: {
      rule: { name: 'Newsletters', exists: true },
      no_rule: false,
      group: { name: 'bulk', exists: true },
      no_group: false,
      vmta: { name: 'vmta-3', exists: true },
      source_address: '203.0.113.7',
      node: 'node-a',
      provider: 'other',
      config_version: { number: 12, kept: true, current: true },
    },
    authentication: {
      dkim: { signed: true, domain: 'example.com', selector: 's1', exists: true },
      return_address: 'b+abc@bounce.example.com',
    },
    delivery: {
      complete: true,
      attempt_count: 3,
      next_attempt: null,
      attempts: [attempt(1, 'deferred', 421), attempt(2, 'deferred', 421), attempt(3, 'delivered', 250)],
      steps: [],
      result: { record_type: 'Delivery', at: '2027-01-02T10:03:00Z', response: '250 answer 3', code: 250, cause: null },
    },
  }
}

async function open(found: Found, permissions = ['*']): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  vi.mocked(apiFetch).mockResolvedValue({ data: found })
  const wrapper = mount(Investigation, {
    global: { stubs: { RouterLink: { props: ['to'], methods: { href(to: RouteLocationRaw) {
      if (typeof to === 'string') return to
      if (!('path' in to)) return ''
      return to.path + (to.query ? '?' + stringifyQuery(to.query) : '')
    } }, template: '<a :href="href(to)"><slot /></a>' } } },
  })
  await flushPromises()
  return wrapper
}
const part = (wrapper: VueWrapper, name: string): string => wrapper.get(`[data-part="${name}"]`).text()

describe('Message investigation', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('tells the story of a message in four parts', async () => {
    const wrapper = await open(recorded())
    expect(apiFetch).toHaveBeenCalledWith('/messages/m%2F1/investigation', { signal: expect.any(AbortSignal) })
    expect(wrapper.findAll('[data-part]').map((p) => p.attributes('data-part'))).toEqual([
      'submission',
      'routing',
      'authentication',
      'delivery',
    ])
    expect(part(wrapper, 'submission')).toContain('app-mailer')
    expect(part(wrapper, 'submission')).toContain('10.0.0.5:587')
    expect(part(wrapper, 'routing')).toContain('Newsletters')
    expect(part(wrapper, 'routing')).toContain('bulk')
    expect(part(wrapper, 'routing')).toContain('203.0.113.7')
    expect(part(wrapper, 'routing')).toContain('Version 12')
    expect(part(wrapper, 'authentication')).toContain('example.com')
    expect(part(wrapper, 'authentication')).toContain('selector s1')
    expect(part(wrapper, 'authentication')).toContain('b+abc@bounce.example.com')
    const attempts = wrapper.findAll('.attempts li').map((li) => li.text())
    expect(attempts).toHaveLength(3)
    expect(attempts[0]).toContain('Attempt 1')
    expect(attempts[0]).toContain('Temporary refusal')
    expect(attempts[0]).toContain('421 answer 1')
    expect(attempts[2]).toContain('Delivered')
    expect(wrapper.find('[data-notice]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('no longer exists')
  })

  it('marks what the configuration no longer has, without replacing it', async () => {
    const found = recorded()
    found.routing.rule = { name: 'Newsletters', exists: false }
    found.routing.group = { name: 'bulk', exists: false }
    found.routing.config_version = { number: 12, kept: false, current: false }
    found.authentication.dkim!.exists = false
    const wrapper = await open(found)
    expect(wrapper.get('[data-name="rule"]').text()).toContain('Newsletters')
    expect(wrapper.get('[data-name="rule"]').text()).toContain('no longer exists')
    expect(wrapper.get('[data-name="rule"]').find('a').exists()).toBe(false)
    expect(wrapper.get('[data-name="group"]').text()).toContain('no longer exists')
    const version = wrapper.get('[data-name="version"]')
    expect(version.text()).toContain('Version 12')
    expect(version.text()).toContain('has changed since')
    expect(version.find('a').exists()).toBe(false)
    expect(wrapper.get('[data-name="dkim"]').text()).toContain('no longer the one')
  })

  it('says what was not recorded and how to record it', async () => {
    const found = recorded()
    found.recording = { facts: false, facts_now: false }
    found.submission = { recorded: false, via: null, by: null, client_address: null, at: '2027-01-02T10:00:00Z' }
    found.routing = { ...found.routing, rule: null, group: null, source_address: null, config_version: null }
    found.authentication.dkim = null
    const wrapper = await open(found)
    const notice = wrapper.get('[data-notice="not-recorded"]').text()
    expect(notice).toContain('was not recorded')
    expect(notice).toContain('Record how messages were handled')
    expect(part(wrapper, 'submission')).toContain('Not recorded for this message')
    expect(part(wrapper, 'routing')).toContain('Not recorded for this message')
    expect(part(wrapper, 'authentication')).toContain('Not recorded for this message')
    // What Mail Logs always had is still shown.
    expect(part(wrapper, 'routing')).toContain('vmta-3')
  })

  it('shows a message that is still waiting and attempts that are missing', async () => {
    const found = recorded()
    found.message = { ...found.message, state: 'waiting', finished: false }
    found.delivery = {
      ...found.delivery,
      complete: false,
      attempt_count: 5,
      attempts: [attempt(5, 'deferred', 421)],
      result: null,
      next_attempt: '2027-01-02T11:00:00Z',
    }
    const wrapper = await open(found)
    expect(wrapper.text()).toContain('This message is not finished')
    expect(wrapper.get('[data-notice="attempts"]').text()).toContain('5 attempts were made')
    expect(wrapper.get('[data-notice="waiting"]').text()).toContain('next attempt')
  })

  it('says when no rule matched and when nothing was signed', async () => {
    const found = recorded()
    found.routing.rule = null
    found.routing.no_rule = true
    found.routing.group = null
    found.routing.no_group = true
    found.authentication.dkim = { signed: false, domain: null, selector: null, exists: false }
    const wrapper = await open(found)
    expect(part(wrapper, 'routing')).toContain('No rule matched')
    expect(part(wrapper, 'routing')).toContain('KumoMTA chose the sending IP by itself')
    expect(part(wrapper, 'authentication')).toContain('Not signed')
  })

  it('offers only the links the user may open', async () => {
    const links = (wrapper: VueWrapper) => wrapper.findAll('[data-part] a').map((a) => a.attributes('href'))
    expect(links(await open(recorded()))).toEqual([
      '/outbound/routing?rule=Newsletters', '/outbound/vmtas?vmta=vmta-3',
      '/outbound/sending-ips?address=203.0.113.7', '/operations/cluster?node=node-a', '/providers?provider=other',
      '/operations/config-history?version=12', '/domain-safety/health?domain=example.com',
      '/operations/suppression-causes?cause=temporary', '/operations/suppression-causes?cause=temporary',
    ])
    const retired = recorded()
    retired.routing.config_version!.current = false
    retired.routing.config_version!.kept = false
    expect(links(await open(retired))).not.toContain('/outbound/routing?rule=Newsletters')
    expect(links(await open(retired))).not.toContain('/operations/config-history?version=12')
    expect(links(await open(recorded(), ['mail:read']))).toEqual([])
  })

  it('shows why a message cannot be shown', async () => {
    vi.mocked(apiFetch).mockRejectedValue(new Error('nothing is known about this message'))
    useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['*'] }
    const wrapper = mount(Investigation, { global: { stubs: { RouterLink: true } } })
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toBe('nothing is known about this message')
  })
})
