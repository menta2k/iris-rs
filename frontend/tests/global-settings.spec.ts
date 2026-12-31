import { useAuthStore } from '../src/stores/auth'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Operations from '../src/pages/operations/Operations.vue'
import { apiFetch } from '../src/services/http'
import type { ReturnAddresses } from '../src/services/returnAddresses'

const saved = {
  bounce_domain: 'bounce.example.com',
  signed_return_addresses: false,
  suppression_ttl_secs: 2592000,
  auto_suppress_hard_bounces: true,
  soft_bounce_threshold: 5,
  fbl_require_verification: true,
  record_message_events: false,
  cluster_throttles: false,
  add_message_id: false,
  record_message_facts: false,
  max_retry_secs: null as number | null,
  check_dns_servers: [] as string[],
}
const applies = {
  bounce_domain: 'apply',
  signed_return_addresses: 'apply',
  suppression_ttl_secs: 'live',
  auto_suppress_hard_bounces: 'live',
  soft_bounce_threshold: 'live',
  fbl_require_verification: 'live',
  record_message_events: 'apply',
  cluster_throttles: 'apply',
  add_message_id: 'apply',
  record_message_facts: 'apply',
  max_retry_secs: 'apply',
  check_dns_servers: 'live',
}

const domain = (from: string) => ({
  from_domain: from,
  bounce_domain: `bounce.${from}`,
  mx: ['mx10.example.net', 'mx11.example.net'],
  spf: 'v=spf1 ip4:203.0.113.1 -all',
})
let records: ReturnAddresses
let shared_limits: { clustered: boolean; from_file: boolean }

async function open(): Promise<VueWrapper> {
  const wrapper = mount(Operations)
  await flushPromises()
  return wrapper
}

async function save(wrapper: VueWrapper): Promise<string> {
  await wrapper.findAll('button').find((b) => b.text() === 'Save settings')!.trigger('click')
  await flushPromises()
  return wrapper.find('[role="status"]').text()
}

describe('Global settings', () => {
  beforeEach(() => {
    shared_limits = { clustered: true, from_file: false }
    records = { enabled: false, from_file: false, problem: null, domains: [] }
    setActivePinia(createPinia())
    useAuthStore().user = {id:'owner',email:'owner@example.test',roles:[],permissions:['settings:read','settings:write']}
    vi.clearAllMocks()
    vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { body?: unknown }) => {
      if (path.endsWith('/return-addresses')) return { data: records }
      return { data: { ...saved, ...(options?.body as object | undefined) }, applies, shared_limits }
    })
  })

  it('states for each setting when it takes effect', async () => {
    const wrapper = await open()
    for (const [name, when] of Object.entries(applies)) {
      const text = wrapper.get(`[data-setting="${name}"]`).text()
      expect(text).toContain(when === 'apply' ? 'after Apply config' : 'within 10 seconds')
    }
  })

  it('asks for Apply config only when a setting needs it', async () => {
    const wrapper = await open()
    await wrapper.get('[data-setting="soft_bounce_threshold"] input').setValue(3)
    expect(await save(wrapper)).not.toContain('Apply config')

    await wrapper.get('[data-setting="bounce_domain"] input').setValue('b.example.com')
    expect(await save(wrapper)).toContain('Apply config')
    expect(await save(wrapper)).not.toContain('Apply config')

    await wrapper.get('[data-setting="record_message_events"] input').setValue(true)
    expect(await save(wrapper)).toContain('Apply config to start recording')

    await wrapper.get('[data-setting="add_message_id"] input').setValue(true)
    expect(await save(wrapper)).toContain('Apply config to start adding a Message-ID')

    await wrapper.get('[data-setting="record_message_facts"] input').setValue(true)
    const text = await save(wrapper)
    expect(text).toContain('Apply config to start recording how messages are handled')
    expect(text).toContain('KumoMTA restarts once')
  })

  it('sets the DNS servers that the checks ask, or leaves it to the node', async () => {
    const wrapper = await open()
    const field = wrapper.get('[data-setting="check_dns_servers"]')
    expect((field.get('input').element as HTMLInputElement).value).toBe('')
    expect(field.text()).toContain('Takes effect within 10 seconds.')

    await field.get('input').setValue('1.1.1.1,  8.8.8.8')
    await save(wrapper)
    expect(vi.mocked(apiFetch).mock.calls.at(-2)![1]).toMatchObject({
      body: { check_dns_servers: ['1.1.1.1', '8.8.8.8'] },
    })

    await field.get('input').setValue('')
    await save(wrapper)
    expect(vi.mocked(apiFetch).mock.calls.at(-2)![1]).toMatchObject({ body: { check_dns_servers: [] } })
  })

  it('sets for how long mail is retried, in hours or days, or leaves it to KumoMTA', async () => {
    const wrapper = await open()
    const field = wrapper.get('[data-setting="max_retry_secs"]')
    expect((field.get('input').element as HTMLInputElement).value).toBe('')
    expect(field.text()).toContain('7 days')

    await field.get('input').setValue(2)
    expect(await save(wrapper)).toContain('Apply config to retry mail for 2 days')
    expect(vi.mocked(apiFetch).mock.calls.at(-2)![1]).toMatchObject({ body: { max_retry_secs: 172800 } })

    await field.get('select').setValue(3600)
    await field.get('input').setValue(12)
    expect(await save(wrapper)).toContain('Apply config to retry mail for 12 hours')

    await field.get('input').setValue('')
    expect(await save(wrapper)).toContain('Apply config to retry mail as long as KumoMTA does by itself')
    const sent = vi.mocked(apiFetch).mock.calls.filter((c) => (c[1] as { method?: string } | undefined)?.method === 'PUT').at(-1)![1]
    expect(sent).toMatchObject({ body: { max_retry_secs: null } })
  })

  it('shows a stored retry time in its largest whole unit', async () => {
    saved.max_retry_secs = 129600
    const wrapper = await open()
    const field = wrapper.get('[data-setting="max_retry_secs"]')
    expect((field.get('input').element as HTMLInputElement).value).toBe('36')
    expect((field.get('select').element as HTMLSelectElement).value).toBe('3600')
    saved.max_retry_secs = null
  })

  it('lists the DNS records after signed return addresses are turned on', async () => {
    const wrapper = await open()
    expect(wrapper.find('pre').exists()).toBe(false)
    records = { enabled: true, from_file: false, problem: null, domains: [domain('cars.test'), domain('jobs.test')] }
    await wrapper.get('[data-setting="signed_return_addresses"] input').setValue(true)
    expect(await save(wrapper)).toContain('Create the DNS records below')
    expect(wrapper.get('pre').text().split('\n')).toEqual([
      'bounce.cars.test. IN MX 10 mx10.example.net.',
      'bounce.cars.test. IN MX 10 mx11.example.net.',
      'bounce.cars.test. IN TXT "v=spf1 ip4:203.0.113.1 -all"',
      'bounce.jobs.test. IN MX 10 mx10.example.net.',
      'bounce.jobs.test. IN MX 10 mx11.example.net.',
      'bounce.jobs.test. IN TXT "v=spf1 ip4:203.0.113.1 -all"',
    ])
  })

  it('shares sending limits after Apply config', async () => {
    const wrapper = await open()
    await wrapper.get('[data-setting="cluster_throttles"] input').setValue(true)
    expect(await save(wrapper)).toContain('Apply config to share sending limits between all nodes')
    await wrapper.get('[data-setting="cluster_throttles"] input').setValue(false)
    expect(await save(wrapper)).toContain('let each node count')
  })

  it.each([
    [{ clustered: false, from_file: true }, 'not a cluster'],
    [{ clustered: true, from_file: true }, 'configuration file of this node'],
  ])('says why shared limits do not follow the setting', async (state, reason) => {
    shared_limits = state
    const wrapper = await open()
    expect(wrapper.get('[data-setting="cluster_throttles"]').text()).toContain(reason)
    await wrapper.get('[data-setting="cluster_throttles"] input').setValue(true)
    expect(await save(wrapper)).toBe('✓Global settings saved')
  })

  it('says why nothing is signed', async () => {
    records = { enabled: true, from_file: true, problem: null, domains: [] }
    const text = (await open()).get('[data-setting="signed_return_addresses"]').text()
    expect(text).toContain('configuration file of this node')
    expect(text).toContain('no sending domain has an enabled DKIM key')
  })

  it('names what else uses a bounce domain', async () => {
    records = { enabled: true, from_file: false, problem: 'b.test is a sending domain (DKIM)', domains: [] }
    const text = (await open()).get('[data-setting="signed_return_addresses"]').text()
    expect(text).toContain('b.test is a sending domain')
    expect(text).not.toContain('no sending domain has')
  })

  it('warns about bounces to the previous domain when both change', async () => {
    const wrapper = await open()
    await wrapper.get('[data-setting="bounce_domain"] input').setValue('bounce.{domain}')
    await wrapper.get('[data-setting="signed_return_addresses"] input').setValue(true)
    expect(await save(wrapper)).toContain('Later bounces to bounce.example.com are then refused')
  })
})
