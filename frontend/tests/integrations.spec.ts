import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import BlocklistCheck from '../src/components/BlocklistCheck.vue'
import IntegrationBadge from '../src/components/IntegrationBadge.vue'
import KumoConfig from '../src/pages/operations/KumoConfig.vue'
import { ApiError, apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

function signIn(...permissions: string[]): void {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
}

beforeEach(() => {
  setActivePinia(createPinia())
  vi.mocked(apiFetch).mockReset()
})

describe('IntegrationBadge', () => {
  it('says that an integration is off, and why', async () => {
    signIn('settings:read')
    vi.mocked(apiFetch).mockResolvedValue({
      data: [{ name: 'certificates', mode: 'disabled', reason: 'no ACME account' }],
    })
    const badge = mount(IntegrationBadge, { props: { name: 'certificates' } })
    await flushPromises()
    expect(badge.text()).toContain('Off')
    expect(badge.text()).toContain('no ACME account')
  })

  it('does not ask without permission', async () => {
    signIn('monitoring:read')
    mount(IntegrationBadge, { props: { name: 'mailbox' } })
    await flushPromises()
    expect(apiFetch).not.toHaveBeenCalled()
  })
})

describe('BlocklistCheck', () => {
  it('does not call an address clean if a list gave no answer', async () => {
    vi.mocked(apiFetch).mockResolvedValue({
      data: {
        ip: '192.0.2.1',
        listed: null,
        lists: [
          { zone: 'a.example', result: 'not_listed', detail: '' },
          { zone: 'b.example', result: 'unknown', detail: 'DNS lookup timed out' },
        ],
      },
    })
    const check = mount(BlocklistCheck)
    await check.find('input').setValue('192.0.2.1')
    await check.find('form').trigger('submit')
    await flushPromises()
    expect(check.text()).toContain('Not known whether 192.0.2.1 is listed')
    expect(check.text()).toContain('DNS lookup timed out')
  })
})

describe('service control', () => {
  function reply(result: () => unknown): void {
    vi.mocked(apiFetch).mockImplementation(async (path: string) => {
      if (path === '/service-control') return result()
      throw new ApiError(503, 'UNAVAILABLE', 'not needed here')
    })
  }

  async function reload() {
    signIn('*')
    const page = mount(KumoConfig)
    await flushPromises()
    await page.find('.svc-row button').trigger('click')
    await flushPromises()
    return page
  }

  it('shows the node and what the hook said', async () => {
    reply(() => ({ data: { status: 'done', action: 'reload', node_id: 'mx1', summary: 'policy ok' } }))
    expect((await reload()).find('.svc-row').text()).toContain('Reloaded on mx1. policy ok')
  })

  it('does not present a simulated reload as a real one', async () => {
    reply(() => ({
      data: { status: 'done', action: 'reload', node_id: 'mx1', summary: 'stub', simulated: true },
    }))
    expect((await reload()).find('.svc-row').text()).toContain('nothing was really reloaded')
  })

  it('shows why the hook failed', async () => {
    reply(() => {
      throw new ApiError(502, 'UPSTREAM', 'unit not found')
    })
    const page = await reload()
    expect(page.find('.error').text()).toContain('unit not found')
    expect(page.find('.svc-row .ok').exists()).toBe(false)
  })
})
