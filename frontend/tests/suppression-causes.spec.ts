import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import SuppressionCauses from '../src/pages/operations/SuppressionCauses.vue'
import BounceRules from '../src/pages/operations/BounceRules.vue'
import { apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const DAY = 86_400
const row = (cause: string, label: string, policy: object | null, numbers = { failures: 0, suppressed: 0, would: 0 }) => ({
  cause, label, can_suppress: policy !== null, policy, numbers,
})
const causes = () => [
  row('domain_missing', 'Domain does not exist', { mode: 'on', threshold: 1, period_secs: null, durations: [30 * DAY], description: 'at once, for 30 days' }, { failures: 4, suppressed: 2, would: 0 }),
  row('mailbox_full', 'Mailbox full', { mode: 'watch', threshold: 3, period_secs: 3 * DAY, durations: [7 * DAY, 30 * DAY], description: 'after 3 such failures within 3 days, for 7 days, then for 30 days' }, { failures: 9, suppressed: 0, would: 2 }),
  row('sender_blocked', 'Our IP or domain is blocked', null, { failures: 5, suppressed: 0, would: 0 }),
]
const events = [
  { at: '2026-01-02T10:00:00Z', cause: 'domain_missing', target: '@gone.test', suppressed: true, failures: 1, step: 1 },
  { at: '2026-01-02T09:00:00Z', cause: 'mailbox_full', target: 'full@x.test', suppressed: false, failures: 3, step: 1 },
]
let wrapper: VueWrapper
let saveError: ApiError | null

async function open(page: typeof SuppressionCauses | typeof BounceRules, permissions = ['*']): Promise<void> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  wrapper = mount(page, { global: { directives: { focusTrap: {} }, stubs: { RouterLink: { template: '<a><slot /></a>' } } } })
  await flushPromises()
}
async function press(text: string, nth = 0): Promise<void> {
  await wrapper.findAll('button').filter((b) => b.text() === text)[nth]?.trigger('click')
  await flushPromises()
}
const calls = (method: string): [string, { body: Record<string, unknown> }][] =>
  vi.mocked(apiFetch).mock.calls.filter((c) => (c[1] as { method?: string } | undefined)?.method === method) as never

describe('Suppression Causes', () => {
  beforeEach(() => {
    saveError = null
    vi.mocked(apiFetch).mockReset()
    vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { method?: string }) => {
      if (options?.method === 'PUT') {
        if (saveError) throw saveError
        return {}
      }
      if (path === '/suppression-causes/events') return { data: events }
      if (path === '/suppression-causes') return { data: causes(), meta: { days: 7 } }
      if (path === '/bounce-rules') return { data: [] }
      if (path === '/bounce-rules/test') {
        return { data: { rule: null, action: 'count', explanation: 'old words', cause: 'mailbox_full', cause_label: 'Mailbox full', assigned_by: null, outcome: 'watch', summary: 'Mailbox full. Only watched: nothing is suppressed.' } }
      }
      return { data: [] }
    })
  })

  it('shows what happens per cause and the numbers of the last days', async () => {
    await open(SuppressionCauses)
    const rows = wrapper.findAll('tbody tr').map((r) => r.text())
    expect(rows[0]).toContain('Domain does not exist')
    expect(rows[0]).toContain('Suppress the whole domain at once, for 30 days')
    expect(rows[1]).toContain('Only watch: after 3 such failures within 3 days, for 7 days, then for 30 days')
    expect(rows[1]).toMatch(/9\s*0\s*2/)
    expect(rows[2]).toContain('Never suppresses the recipient')
    expect(wrapper.text()).toContain('last 7 days')
    // What was done, in words.
    expect(wrapper.text()).toContain('the whole domain gone.test')
    expect(wrapper.text()).toContain('would have been suppressed')
  })

  it('saves a policy, without a period when the first failure suppresses', async () => {
    await open(SuppressionCauses)
    await press('Change', 1)
    const dialog = wrapper.get('[role="dialog"]')
    expect(dialog.text()).toContain('Mailbox full')
    await dialog.get('select[name="mode"]').setValue('on')
    await dialog.get('input[name="threshold"]').setValue(5)
    await dialog.get('form').trigger('submit')
    await flushPromises()
    expect(calls('PUT')[0]).toEqual(['/suppression-causes/mailbox_full', {
      method: 'PUT', body: { mode: 'on', threshold: 5, period_secs: 3 * DAY, durations: [7 * DAY, 30 * DAY] },
    }])
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false)
    expect(wrapper.get('[role="status"]').text()).toContain('Apply config')

    await press('Change', 1)
    await wrapper.get('input[name="threshold"]').setValue(1)
    expect(wrapper.find('input[name="period"]').exists()).toBe(false)
    await wrapper.get('[role="dialog"] form').trigger('submit')
    await flushPromises()
    // The list still says watch: the server is a fixture.
    expect(calls('PUT')[1][1].body).toEqual({ mode: 'watch', threshold: 1, durations: [7 * DAY, 30 * DAY] })
  })

  it('adds and removes steps, and only the last can be for good', async () => {
    await open(SuppressionCauses)
    await press('Change', 0)
    await press('Add a step')
    const steps = () => wrapper.findAll('select[name="duration"]')
    expect(steps()).toHaveLength(2)
    expect(steps()[0].findAll('option').map((o) => o.text())).not.toContain('For good')
    await steps()[1].setValue(0)
    await wrapper.get('[role="dialog"] form').trigger('submit')
    await flushPromises()
    expect(calls('PUT')[0][1].body.durations).toEqual([30 * DAY, 0])
  })

  it('keeps the form open and says why when the server refuses', async () => {
    saveError = new ApiError(400, 'VALIDATION', 'give one to three durations')
    await open(SuppressionCauses)
    await press('Change', 0)
    await wrapper.get('[role="dialog"] form').trigger('submit')
    await flushPromises()
    expect(wrapper.get('[role="dialog"] [role="alert"]').text()).toBe('give one to three durations')
  })

  it('cannot be changed without the permission', async () => {
    await open(SuppressionCauses, ['suppression:read'])
    expect(wrapper.findAll('button').some((b) => b.text() === 'Change')).toBe(false)
  })

  it('tries an answer and says what it is taken for', async () => {
    await open(SuppressionCauses)
    await wrapper.get('textarea').setValue('452 4.2.2 over quota')
    await wrapper.get('.reply-tester form').trigger('submit')
    await flushPromises()
    expect(wrapper.get('.reply-tester [role=status]').text()).toContain('Mailbox full. Only watched')
    expect(wrapper.findAll('tbody tr')[1].classes()).toContain('hit')
  })

  it('lets an own rule give a cause', async () => {
    await open(BounceRules)
    await press('Add rule')
    const dialog = wrapper.get('[role="dialog"]')
    await dialog.get('input[type="text"]').setValue('quota exceeded')
    await dialog.get('select').setValue('assign')
    await dialog.get('select[name="cause"]').setValue('mailbox_full')
    await dialog.get('form').trigger('submit')
    await flushPromises()
    const [path, sent] = calls('POST').find((c) => c[0] === '/bounce-rules')!
    expect(path).toBe('/bounce-rules')
    expect(sent.body).toMatchObject({ pattern: 'quota exceeded', action: 'assign', cause: 'mailbox_full' })
  })
})
