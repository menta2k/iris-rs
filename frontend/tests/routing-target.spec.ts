// A routing rule sends through a VMTA group or a single VMTA, chosen from a list.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/', query: {}, params: {}, meta: { resource: 'routing' } }),
}))

import CrudList from '../src/pages/outbound/CrudList.vue'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const rule = { id: 'r1', priority: 1, match_type: 'recipient_domain', match_recipient: 'x.test', egress_pool: 'gone', enabled: true }

async function open(button: RegExp): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['*'] }
  vi.mocked(apiFetch).mockImplementation(async (path: string) => {
    if (path.startsWith('/vmta-groups')) return { data: [{ name: 'bulk', enabled: true }, { name: 'old', enabled: false }] }
    if (path.startsWith('/vmtas')) return { data: [{ name: 'v1', enabled: true }, { name: 'bulk', enabled: true }] }
    return { data: path.startsWith('/routing-rules') ? [rule] : [] }
  })
  const page = mount(CrudList, { global: { directives: { focusTrap: {} }, stubs: { teleport: true } } })
  await flushPromises()
  await page.findAll('button').find((b) => button.test(b.text()))!.trigger('click')
  await flushPromises()
  return page
}

describe('Target of a routing rule', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.mocked(apiFetch).mockReset()
  })

  it('offers groups and single VMTAs, and must be chosen', async () => {
    const page = await open(/^\+ New/)
    const target = page.get('#field-egress_pool')
    const groups = target.findAll('optgroup').map((g) => [g.attributes('label'), g.findAll('option').map((o) => o.text())])
    // A group wins over a VMTA with the same name.
    expect(groups).toEqual([['VMTA groups', ['bulk', 'old (disabled)']], ['Single VMTAs', ['v1']]])
    await target.trigger('blur')
    expect(page.text()).toContain('Egress pool is required')
    await target.setValue('v1')
    expect((target.element as HTMLSelectElement).value).toBe('v1')
  })

  it('keeps a target that no longer exists, and says so', async () => {
    const page = await open(/^Edit/i)
    const target = page.get('#field-egress_pool')
    expect((target.element as HTMLSelectElement).value).toBe('gone')
    expect(target.text()).toContain('gone (not found)')
  })
})
