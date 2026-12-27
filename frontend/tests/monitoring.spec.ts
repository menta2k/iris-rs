import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import CrudList from '../src/pages/outbound/CrudList.vue'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const ACCOUNT = { id: 'a1', provider: 'x', protocol: 'pop3', host: 'pop.example', username: 'seed@x.example', enabled: true }

async function open(resource: string, replies: Record<string, unknown>): Promise<VueWrapper> {
  vi.mocked(apiFetch).mockImplementation(async (path: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${path.split('?')[0]}`
    return (replies[key] ?? { data: [] }) as never
  })
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/', component: CrudList, meta: { resource } }],
  })
  await router.push('/')
  const page = mount(CrudList, {
    global: { plugins: [router], stubs: { teleport: true }, directives: { focusTrap: {} } },
  })
  await flushPromises()
  return page
}

beforeEach(() => {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['monitoring:read', 'monitoring:write'] }
})

describe('Inbox accounts', () => {
  it('says why an account cannot be verified', async () => {
    const page = await open('monitoringAccounts', {
      'GET /monitoring/accounts': { data: [ACCOUNT] },
      'POST /monitoring/accounts/a1/verify': {
        data: { verified: false, reason: 'the mailbox refused the user name or password' },
      },
    })
    await page.findAll('button').find((b) => b.text() === 'Verify')!.trigger('click')
    await flushPromises()
    expect(page.find('[role=alert]').text()).toContain('refused the user name or password')
  })

  it('does not present a simulated check as a real one', async () => {
    const page = await open('monitoringAccounts', {
      'GET /monitoring/accounts': { data: [ACCOUNT] },
      'POST /monitoring/accounts/a1/verify': { data: { verified: true, simulated: true } },
    })
    await page.findAll('button').find((b) => b.text() === 'Verify')!.trigger('click')
    await flushPromises()
    expect(page.find('[role=status]').text()).toContain('simulated')
  })
})

describe('Inbox probes', () => {
  it('says that POP3 cannot tell spam from inbox', async () => {
    const page = await open('monitoringProbes', {
      'GET /monitoring/probes': {
        data: [{ id: 'p', subject: 's', status: 'fetched', placement: 'unknown', reason: null }],
      },
    })
    expect(page.text()).toContain('Arrived; POP3 cannot tell inbox from spam')
  })

  it('offers the accounts to choose from', async () => {
    const page = await open('monitoringProbes', {
      'GET /monitoring/accounts': { data: [ACCOUNT] },
    })
    await page.findAll('button').find((b) => b.text().startsWith('+ New'))!.trigger('click')
    expect(page.find('#field-account_id').text()).toContain('seed@x.example (pop.example)')
  })
})
