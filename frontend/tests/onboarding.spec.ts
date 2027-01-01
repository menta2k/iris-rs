import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
const push = vi.fn()
vi.mock('vue-router', () => ({ useRoute: () => ({ params: { domain: 'new.example' } }), useRouter: () => ({ push }) }))

import Onboarding from '../src/pages/domain-safety/Onboarding.vue'
import Onboardings from '../src/pages/domain-safety/Onboardings.vue'
import { apiFetch, ApiError } from '../src/services/http'
import { RESOURCES } from '../src/pages/outbound/resources'
import { useAuthStore } from '../src/stores/auth'

const TITLES = ['Add domain', 'Generate DKIM keys', 'Configure DNS records', 'Verify SPF and DKIM', 'Configure DMARC', 'Configure bounce domain', 'Select VMTA group', 'Configure routing', 'Run policy simulation', 'Send test message', 'Verify delivery', 'Activate']
const KEYS = ['domain', 'dkim', 'dns', 'verify', 'dmarc', 'bounce_domain', 'group', 'routing', 'simulation', 'test', 'delivery', 'activate']
const OPTIONAL = ['dns', 'dmarc', 'bounce_domain', 'activate']
function viewOf(done: string[], extra: Record<string, unknown> = {}) {
  const steps = KEYS.map((key, n) => ({ step: n + 1, key, title: TITLES[n], status: done.includes(key) ? 'done' : 'missing', required: !OPTIONAL.includes(key), detail: `about ${key}` }))
  return {
    onboarding: { domain: 'new.example', state: 'in_progress', pool: null, listeners: [], test_recipient: null, skipped: [], created_dkim: true, created_rule: null, started_by: 'a@b.c', started_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z', ...(extra.onboarding as object) },
    steps,
    next_step: KEYS.find((k) => !done.includes(k)) ?? null,
    records: [{ check: 'dkim', type: 'TXT', name: 's1._domainkey.new.example', value: 'v=DKIM1; k=rsa; p=AAAA', status: 'failing', detail: 'no record', advice: 'publish it' }],
    dkim: { selector: 's1', enabled: true, name: 's1._domainkey.new.example', value: 'v=DKIM1; k=rsa; p=AAAA' },
    pending_changes: extra.pending ?? false,
  }
}
let wrapper: VueWrapper
let current = viewOf(['domain', 'dkim'])
let failure: ApiError | null = null

async function open(page: typeof Onboarding | typeof Onboardings, permissions = ['*']): Promise<void> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  wrapper = mount(page, { global: { stubs: { RouterLink: { template: '<a><slot /></a>' } } } })
  await flushPromises()
}
async function press(text: string): Promise<void> {
  await wrapper.findAll('button').find((b) => b.text().includes(text))?.trigger('click')
  await flushPromises()
}
const calls = (method: string): [string, { body?: Record<string, unknown> }][] =>
  vi.mocked(apiFetch).mock.calls.filter((c) => (c[1] as { method?: string } | undefined)?.method === method) as never

beforeEach(() => {
  current = viewOf(['domain', 'dkim'])
  failure = null
  push.mockReset()
  vi.mocked(apiFetch).mockReset()
  vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { method?: string }) => {
    if (options?.method && failure) throw failure
    if (path === '/dkim-domains' || path === '/domains/health') return { data: [] }
    if (path === '/vmta-groups') return { data: [{ name: 'bulk' }, { name: 'other' }] }
    if (path === '/listeners') return { data: [{ id: 'l1', name: 'in', kind: 'submission', allowed_from_domains: ['old.example'] }, { id: 'l2', name: 'open', kind: 'submission', allowed_from_domains: [] }] }
    if (path === '/onboardings') return options?.method
      ? { data: { ...current, onboarding: { ...current.onboarding, domain: 'other.example' } } }
      : { data: [current.onboarding] }
    if (path.endsWith('/tests')) return { data: [{ id: 't1', recipient: 'me@example.org', node: 'n1', sent_by: 'a@b.c', sent_at: '2026-01-01T00:00:00Z', fate: { status: 'delivered', answer: '250 ok', source: 'vmta-1', at: null } }] }
    if (path.endsWith('/simulate')) return { data: { result: { decision: 'accepted', text: null, pool: 'bulk', sources: [{ name: 'vmta-1', ip: '192.0.2.1' }], signatures: [{ domain: 'new.example', selector: 's1' }], sender_after: null } } }
    return { data: current }
  })
})

describe('Add Sending Domain', () => {
  it('starts a domain and opens its setup', async () => {
    await open(Onboardings)
    expect(wrapper.text()).toContain('new.example')
    expect(wrapper.text()).toContain('Being set up')
    await press('Add domain')
    await wrapper.get('#onboarding-domain').setValue(' Other.Example ')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(calls('POST')[0][1].body).toEqual({ domain: 'Other.Example' })
    expect(push).toHaveBeenCalledWith({ path: '/domain-safety/onboarding/other.example' })
  })

  it('says why a domain cannot be started and hides the form from a reader', async () => {
    await open(Onboardings)
    failure = new ApiError(400, 'VALIDATION', 'not a domain name')
    await press('Add domain')
    await wrapper.get('#onboarding-domain').setValue('nope')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(wrapper.find('[role="alert"]').text()).toContain('not a domain name')
    expect(push).not.toHaveBeenCalled()
    await open(Onboardings, ['dkim:read'])
    expect(wrapper.find('form').exists()).toBe(false)
  })

  it('shows the twelve steps and opens the next one with its records', async () => {
    await open(Onboarding)
    expect(wrapper.findAll('ol.steps > li')).toHaveLength(12)
    expect(wrapper.text()).toContain('2 of 12 steps done')
    const head = wrapper.findAll('button.head')[2]
    expect(head.attributes('aria-expanded')).toBe('true')
    expect(wrapper.text()).toContain('s1._domainkey.new.example')
    expect(wrapper.text()).toContain('Missing or wrong')
  })

  it('saves the chosen group and only offers listeners that have a list', async () => {
    await open(Onboarding)
    await press('7. Select VMTA group')
    await wrapper.find('select').setValue('bulk')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(calls('PATCH')[0][1].body).toEqual({ pool: 'bulk' })
    await press('8. Configure routing')
    const offered = wrapper.findAll('fieldset label').map((l) => l.text())
    expect(offered).toEqual(['in'])
  })

  it('leaves an optional step out', async () => {
    await open(Onboarding)
    await press('5. Configure DMARC')
    await wrapper.find('input[type="checkbox"]').setValue(true)
    await flushPromises()
    expect(calls('PATCH')[0][1].body).toEqual({ skipped: ['dmarc'] })
  })

  it('shows the simulation and the fate of the tests', async () => {
    await open(Onboarding)
    await press('9. Run policy simulation')
    await press('Show what would happen')
    expect(wrapper.find('dl').text()).toContain('vmta-1 (192.0.2.1)')
    expect(wrapper.find('dl').text()).toContain('new.example (s1)')
    await press('11. Verify delivery')
    expect(wrapper.text()).toContain('Delivered')
    expect(wrapper.text()).toContain('250 ok')
  })

  it('sends a test only when the configuration is applied', async () => {
    current = viewOf(['domain', 'dkim'], { pending: true })
    await open(Onboarding)
    await press('10. Send test message')
    const send = wrapper.findAll('button').find((b) => b.text() === 'Send test message')
    await wrapper.find('input[type="email"]').setValue('me@example.org')
    expect(send?.attributes('disabled')).toBeDefined()
    expect(wrapper.text()).toContain('Apply config')
    current = viewOf(['domain', 'dkim'])
    await open(Onboarding)
    await press('10. Send test message')
    await wrapper.find('input[type="email"]').setValue('me@example.org')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(calls('POST')[0]).toEqual(['/onboardings/new.example/test', { method: 'POST', body: { recipient: 'me@example.org' } }])
  })

  it('activates only when the required steps are done', async () => {
    await open(Onboarding)
    await press('12. Activate')
    const button = (): ReturnType<typeof wrapper.find> | undefined => wrapper.findAll('button').find((b) => b.text() === 'Activate')
    expect(button()?.attributes('disabled')).toBeDefined()
    expect(wrapper.text()).toContain('Still to do first: Verify SPF and DKIM')
    current = viewOf(KEYS.filter((k) => k !== 'activate'))
    await open(Onboarding)
    expect(button()?.attributes('disabled')).toBeUndefined()
    await button()?.trigger('click')
    await flushPromises()
    expect(calls('POST')[0][0]).toBe('/onboardings/new.example/activate')
    expect(wrapper.find('[role="status"]').text()).toContain('Apply config')
  })

  it('abandons with only what was ticked, and a reader changes nothing', async () => {
    current = viewOf(['domain', 'dkim'], { onboarding: { created_rule: 'r1' } })
    await open(Onboarding)
    await press('Abandon this setup')
    await wrapper.find('input[value="rule"]').setValue(true)
    await press('Abandon')
    expect(calls('DELETE')[0][1].body).toEqual({ remove: ['rule'] })
    await open(Onboarding, ['dkim:read'])
    expect(wrapper.text()).not.toContain('Abandon this setup')
    await press('7. Select VMTA group')
    expect(wrapper.find('select').exists()).toBe(false)
  })

  it('offers the From domain as a match of a routing rule', () => {
    const fields = RESOURCES.routing.fields
    const match = fields.find((f) => f.key === 'match_type')
    expect(match?.options?.map((x) => x.value)).toContain('sender_domain')
    expect(fields.find((f) => f.key === 'match_sender_domain')?.showWhen).toEqual({ field: 'match_type', equals: ['sender_domain'] })
  })
})
