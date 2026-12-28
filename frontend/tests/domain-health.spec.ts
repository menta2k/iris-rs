import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import DomainHealth from '../src/pages/domain-safety/DomainHealth.vue'
import type { Rotation } from '../src/services/domainHealth'
import { apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const check = (status: string, more = {}) => ({
  check: 'dkim', status, detail: 'found', advice: '', expected: null, last_known: null, ...more,
})
const domain = (name: string, status: string, results: unknown[] = [], rotation: Rotation | null = null) => ({
  id: name, domain: name, selector: 'k1', status, results, rotation,
  checked_at: '2026-01-01T00:00:00Z', changed_at: null,
})
const pending: Rotation = {
  state: 'pending', selector: 'k2', old_selector: null, created_at: '', switched_at: null, removable_at: null,
  record: { name: 'k2._domainkey.a.test', value: 'v=DKIM1; p=NEW' }, old_record_name: null,
}
let data: unknown[]
let wrapper: VueWrapper

async function open(permissions = ['*']): Promise<void> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  wrapper = mount(DomainHealth, { global: { stubs: { RouterLink: { template: '<a><slot /></a>' } } } })
  await flushPromises()
}
async function press(text: string): Promise<void> {
  const button = wrapper.findAll('button').find((b) => b.text().startsWith(text))
  expect(button, text).toBeDefined()
  await button?.trigger('click')
  await flushPromises()
}
const sent = (): string[] =>
  vi.mocked(apiFetch).mock.calls.filter(([, o]) => o?.method).map(([p, o]) => `${o?.method} ${p}`)

beforeEach(() => {
  vi.restoreAllMocks()
  data = []
  vi.mocked(apiFetch).mockReset().mockImplementation(async (path: string, options) => {
    if (path.endsWith('/switch')) {
      throw new ApiError(409, 'NOT_PUBLISHED', 'not published yet', { seen: ['v=DKIM1; p=OTHER'] })
    }
    if (path.endsWith('/changes')) {
      return { data: [{ at: '2026-01-01T00:00:00Z', from_status: 'ok', to_status: 'failing', detail: 'DKIM: ok → failing' }] }
    }
    return options?.method ? { data: {} } : { data }
  })
})

describe('Domain Health', () => {
  it('shows problems first, with the record to publish', async () => {
    data = [
      domain('a.test', 'ok', [check('unknown', { last_known: 'ok' })]),
      domain('b.test', 'failing', [check('failing', { expected: { name: 'k1._domainkey.b.test', value: 'v=DKIM1; p=X' } })]),
    ]
    await open()
    expect(wrapper.findAll('h3').map((h) => h.text())).toEqual(['b.test', 'a.test'])
    expect(wrapper.text()).toContain('k1._domainkey.b.test')
    expect(wrapper.text()).toContain('Iris could not tell this time')
    await press('Check now')
    expect(sent()).toEqual(['POST /domains/b.test/check'])
    await press('Key and history')
    expect(wrapper.text()).toContain('DKIM: ok → failing')
  })

  it('makes a new key and explains why it cannot be used yet', async () => {
    data = [domain('a.test', 'ok')]
    await open()
    await press('Key and history')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    expect(sent()).toEqual(['POST /dkim-domains/a.test/rotation'])

    data = [domain('a.test', 'ok', [], pending)]
    await open()
    await press('Key and history')
    expect(wrapper.text()).toContain('k2._domainkey.a.test')
    await press('Check the record')
    expect(wrapper.text()).toContain('not published yet')
    expect(wrapper.text()).toContain('p=OTHER')
  })

  it('imports a private key', async () => {
    data = [domain('a.test', 'ok')]
    await open()
    await press('Key and history')
    await wrapper.find('.rotation input[type=checkbox]').setValue(true)
    await wrapper.find('.rotation textarea').setValue('-----BEGIN PRIVATE KEY-----')
    await wrapper.find('form').trigger('submit')
    await flushPromises()
    const call = vi.mocked(apiFetch).mock.calls.find(([path]) => path.endsWith('/rotation'))
    expect(call?.[1]?.body).toEqual({ private_key: '-----BEGIN PRIVATE KEY-----' })
    expect(wrapper.find('.rotation textarea').exists()).toBe(false)
  })

  it('asks before it deletes the old key', async () => {
    const switched: Rotation = {
      ...pending, state: 'switched', record: null, old_selector: 'k1',
      removable_at: '2026-01-08T00:00:00Z', old_record_name: 'k1._domainkey.a.test',
    }
    data = [domain('a.test', 'ok', [], switched)]
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await open()
    await press('Key and history')
    await press('Delete the old key now')
    expect(sent()).toEqual([])
    confirm.mockReturnValue(true)
    await press('Delete the old key now')
    expect(sent()).toEqual(['DELETE /dkim-domains/a.test/rotation'])
  })

  it('offers readers no changes', async () => {
    data = [domain('a.test', 'ok', [], pending)]
    await open(['dkim:read'])
    await press('Key and history')
    expect(wrapper.findAll('button').map((b) => b.text())).toEqual(['Less'])
  })
})
