// Importing a DKIM key with a new domain.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/', query: {}, params: {}, meta: { resource: 'dkim' } }),
}))

import CrudList from '../src/pages/outbound/CrudList.vue'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

async function create(key: string): Promise<Record<string, unknown>> {
  const wrapper = mount(CrudList, { global: { directives: { focusTrap: {} }, stubs: { teleport: true } } })
  await flushPromises()
  await wrapper.findAll('button').find((b) => /^\+ New/.test(b.text()))!.trigger('click')
  for (const input of wrapper.findAll('form input:not([type=checkbox])')) await input.setValue('a.test')
  await wrapper.get('form textarea').setValue(key)
  await wrapper.get('form').trigger('submit')
  await flushPromises()
  const call = vi.mocked(apiFetch).mock.calls.find(([, o]) => o?.method === 'POST')
  return call?.[1]?.body as Record<string, unknown>
}

describe('DKIM key import', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
    vi.mocked(apiFetch).mockResolvedValue({ data: [] })
    useAuthStore().user = { id: 'u', email: 'o@b.c', roles: [], permissions: ['*'] }
  })

  it('sends the pasted key', async () => {
    expect(await create('-----BEGIN PRIVATE KEY-----\nx')).toMatchObject({
      domain: 'a.test', private_key: '-----BEGIN PRIVATE KEY-----\nx',
    })
  })

  it('leaves it out to have one made', async () => {
    const body = await create('')
    expect(body.domain).toBe('a.test')
    expect(body).not.toHaveProperty('private_key')
  })
})
