// Spec 027: where mail goes that no routing rule matches.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('../src/composables/useUnsavedChanges', () => ({ useUnsavedChanges: vi.fn() }))

import DefaultRoute from '../src/components/DefaultRoute.vue'
import { apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

let stored: { egress_pool: string | null; kind: string | null; problem: string | null }
let sent: unknown[]
let refuse: string | null

async function open(permissions = ['*']) {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const page = mount(DefaultRoute)
  await flushPromises()
  return page
}

describe('Default route', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    stored = { egress_pool: null, kind: null, problem: null }
    sent = []
    refuse = null
    vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { method?: string; body?: unknown }) => {
      if (path === '/vmta-groups') return { data: [{ name: 'all', enabled: true }] }
      if (path === '/vmtas') return { data: [{ name: 'node-1', enabled: true }] }
      if (options?.method === 'PUT') {
        if (refuse) throw new ApiError(400, 'VALIDATION', refuse)
        sent.push(options.body)
        stored = { ...stored, egress_pool: (options.body as typeof stored).egress_pool }
      }
      return { data: stored }
    })
  })

  it('is chosen from groups and VMTAs, and can be removed', async () => {
    const page = await open()
    expect(page.text()).toContain('does not use the EHLO domain')
    expect(page.findAll('optgroup').map((g) => g.attributes('label'))).toEqual(['VMTA groups', 'Single VMTAs'])
    expect(page.get('button').attributes('disabled')).toBeDefined()
    for (const [value, body] of [['all', 'all'], ['', null]] as const) {
      await page.get('select').setValue(value)
      await page.get('form').trigger('submit')
      await flushPromises()
      expect(sent.at(-1)).toEqual({ egress_pool: body })
      expect(page.get('[role="status"]').text()).toContain('Use Apply config')
    }
  })

  it('keeps the choice and says why it was refused', async () => {
    refuse = 'the VMTA is disabled'
    const page = await open()
    await page.get('select').setValue('node-1')
    await page.get('form').trigger('submit')
    await flushPromises()
    expect(page.get('[role="alert"]').text()).toBe('the VMTA is disabled')
    expect((page.get('select').element as HTMLSelectElement).value).toBe('node-1')
  })

  it('shows a problem, and without the permission only the value', async () => {
    stored = { egress_pool: 'gone', kind: 'vmta', problem: 'the VMTA gone is disabled' }
    const page = await open(['routing:read'])
    expect((page.get('select').element as HTMLSelectElement).value).toBe('gone')
    expect(page.get('select').attributes('disabled')).toBeDefined()
    expect(page.find('button').exists()).toBe(false)
    expect(page.text()).toContain('Not used: the VMTA gone is disabled')
  })
})
