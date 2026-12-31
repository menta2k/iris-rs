import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
  apiDownload: vi.fn(),
}))

import BounceRules from '../src/pages/operations/BounceRules.vue'
import Suppressions from '../src/pages/domain-safety/Suppressions.vue'
import { apiDownload, apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const entry = {
  id: 'e1', address: 'a@x.test', mailclass: '', reason: 'hard-bounce', source: 'log',
  expires_at: null, created_at: '2026-01-01T00:00:00Z', active: true,
}
const lookup = {
  address: 'a@x.test', suppressed: true, entries: [entry],
  cause: { at: '2026-01-01T00:00:00Z', kind: 'Bounce', response: '550 no such user' },
  soft_bounces: null, rule_bounces: [{ pattern: 'full', count: 2, limit: 3, last_at: '2026-01-01T00:00:00Z' }], recent: [], mail_visible: true,
}
const rule = (id: string, position: number) => ({
  id, position, pattern: `full ${id}`, note: '', action: 'suppress', min_attempts: 3, suppress_ttl: null, enabled: true,
})
let wrapper: VueWrapper

async function open(page: typeof Suppressions | typeof BounceRules, permissions = ['*']): Promise<void> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  wrapper = mount(page, { global: { directives: { focusTrap: {} } } })
  await flushPromises()
}
async function press(text: string): Promise<void> {
  await wrapper.findAll('button').find((b) => b.text() === text)?.trigger('click')
  await flushPromises()
}
const calls = (method: string): [string, unknown][] =>
  vi.mocked(apiFetch).mock.calls.filter(([, o]) => (o?.method ?? 'GET') === method).map(([p, o]) => [p, o?.body])

beforeEach(() => {
  vi.restoreAllMocks()
  vi.mocked(apiDownload).mockReset().mockResolvedValue()
  vi.mocked(apiFetch).mockReset().mockImplementation(async (path: string) => {
    if (path.includes('/lookup')) return { data: lookup }
    if (path.includes('/import')) {
      return { data: { added: 2, updated: 0, unchanged: 0, refused: 1, errors: [{ line: 3, reason: 'no address' }] } }
    }
    if (path.endsWith('/test')) return { data: { rule: rule('1', 1), action: 'count', explanation: 'Rule 1 decides.' } }
    if (path.startsWith('/bounce-rules')) return { data: [rule('1', 1), rule('2', 2)] }
    return { data: [entry], meta: { total: 1, page: 1, page_size: 50 } }
  })
})

describe('Suppressions', () => {
  it('explains a whole address and only searches a part', async () => {
    await open(Suppressions)
    await wrapper.find('input[type=search]').setValue('x.test')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(wrapper.text()).not.toContain('What led to it')
    await press('a@x.test')
    expect(wrapper.text()).toContain('a@x.test is suppressed')
    expect(wrapper.text()).toContain('550 no such user')
    expect(calls('GET').at(-2)?.[0]).toContain('search=a%40x.test')
  })

  it('exports what is shown, not what is being typed', async () => {
    await open(Suppressions)
    await wrapper.find('select').setValue('log')
    await flushPromises()
    await wrapper.find('input[type=search]').setValue('typing')
    await press('Export')
    expect(apiDownload).toHaveBeenCalledWith('/suppressions/export?source=log', 'suppressions.csv')
  })

  it('imports a file and names the refused lines', async () => {
    await open(Suppressions)
    await press('Import')
    const file = new File(['a@x.test'], 'list.csv')
    const input = wrapper.find('input[type=file]')
    Object.defineProperty(input.element, 'files', { value: [file] })
    await input.trigger('change')
    await wrapper.find('.drawer form').trigger('submit')
    await flushPromises()
    expect(calls('POST')).toEqual([['/suppressions/import?replace=false', file]])
    expect(wrapper.find('.drawer').text()).toContain('2 added, 0 changed, 0 unchanged, 1 refused')
    expect(wrapper.find('.drawer').text()).toContain('no address')
  })

  it('removes only after a confirmation, and nothing without the permission', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await open(Suppressions)
    await press('Remove')
    expect(calls('DELETE')).toEqual([])
    confirm.mockReturnValue(true)
    await press('Remove')
    expect(calls('DELETE')).toEqual([['/suppressions/e1', undefined]])
    await open(Suppressions, ['suppression:read'])
    const buttons = wrapper.findAll('button').map((b) => b.text())
    expect(buttons).not.toContain('Remove')
    expect(buttons).not.toContain('Import')
    expect(buttons).toContain('Export')
  })
})

describe('Bounce Rules', () => {
  it('moves, tests and adds rules', async () => {
    await open(BounceRules)
    expect(wrapper.text()).toContain('Suppress after 3 failures, as in Global settings')
    await wrapper.find('[aria-label="Move full 1 down"]').trigger('click')
    await flushPromises()
    expect(calls('PUT')).toEqual([['/bounce-rules/order', { ids: ['2', '1'] }]])
    await wrapper.find('textarea').setValue('552 full')
    await wrapper.find('.card form').trigger('submit')
    await flushPromises()
    expect(wrapper.find('[role=status]').text()).toBe('Rule 1 decides.')
    await press('Add rule')
    await wrapper.find('.drawer input').setValue('5.2.2')
    await wrapper.find('.drawer form').trigger('submit')
    await flushPromises()
    expect(calls('POST').at(-1)).toEqual(['/bounce-rules', {
      pattern: '5.2.2', note: '', action: 'suppress', min_attempts: 1, suppress_ttl: null, cause: null, enabled: true,
    }])
    expect(wrapper.find('.drawer').exists()).toBe(false)
  })

  it('shows why a change was refused, and the rules as they are', async () => {
    await open(BounceRules)
    vi.mocked(apiFetch).mockRejectedValueOnce(new ApiError(409, 'CONFLICT', 'the rules have changed meanwhile'))
    await press('↓')
    expect(wrapper.find('[role=alert]').text()).toContain('changed meanwhile')
    expect(wrapper.findAll('tbody tr')).toHaveLength(2)
  })
})
