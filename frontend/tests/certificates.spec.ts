import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Certificates from '../src/pages/operations/Certificates.vue'
import { LETS_ENCRYPT_STAGING } from '../src/services/certificates'
import { ApiError, apiFetch, type RequestOptions } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const ACTIVE = {
  id: 'c1', domain: 'mx.example.com', status: 'active', expires_at: '2027-03-01T00:00:00Z',
  last_error: null, next_attempt_at: null, fingerprint: 'ab', cert_path: '/tls/mx/fullchain.pem',
  key_path: '/tls/mx/key.pem',
}
const PROVIDER = { id: 'p1', name: 'cf', driver: 'cloudflare' }

function serve(replies: Record<string, unknown>): void {
  vi.mocked(apiFetch).mockImplementation(async (path: string, o?: RequestOptions) => {
    const key = `${o?.method ?? 'GET'} ${path}`
    const reply = key in replies ? replies[key] : []
    if (reply instanceof Error) throw reply
    return { data: reply } as never
  })
}

async function open(...permissions: string[]): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const page = mount(Certificates)
  await flushPromises()
  return page
}

const WRITER = ['settings:read', 'settings:write']
beforeEach(() => {
  setActivePinia(createPinia())
  vi.mocked(apiFetch).mockReset()
})

describe('Certificates page', () => {
  it('shows the paths for a listener, and why a renewal failed', async () => {
    serve({
      'GET /acme/certificates': [{ ...ACTIVE, last_error: 'authority is down' }],
      'GET /acme/account': null,
    })
    const page = await open(...WRITER)
    expect(page.text()).toContain('/tls/mx/fullchain.pem')
    expect(page.text()).toContain('Renewal failed: authority is down')
  })

  it('starts with the staging authority', async () => {
    serve({ 'GET /acme/account': null })
    const page = await open(...WRITER)
    const form = page.find('form[aria-label="Certificate authority"]')
    await form.find('input[type=email]').setValue('ops@example.com')
    await form.trigger('submit')
    expect(apiFetch).toHaveBeenCalledWith('/acme/account', {
      method: 'PUT',
      body: { email: 'ops@example.com', directory_url: LETS_ENCRYPT_STAGING },
    })
  })

  it('tests a new token at once and forgets it', async () => {
    serve({
      'GET /acme/account': null,
      'POST /dns-providers': PROVIDER,
      'POST /dns-providers/p1/test': new ApiError(502, 'upstream', 'Invalid API Token'),
    })
    const page = await open(...WRITER)
    const form = page.find('form[aria-label="Add Cloudflare access"]')
    await form.find('input[type=password]').setValue('secret')
    await form.trigger('submit')
    await flushPromises()
    expect(page.find('[role=alert]').text()).toContain('Invalid API Token')
    expect((form.find('input[type=password]').element as HTMLInputElement).value).toBe('')
  })

  it('requests a certificate', async () => {
    serve({
      'GET /acme/account': null,
      'GET /dns-providers': [PROVIDER],
      'POST /acme/certificates': { ...ACTIVE, status: 'pending' },
    })
    const page = await open(...WRITER)
    const form = page.find('form[aria-label="Request a certificate"]')
    await form.find('input').setValue('mx.example.com')
    await form.trigger('submit')
    await flushPromises()
    expect(page.text()).toContain('Requested mx.example.com')
  })

  it('offers no changes to readers', async () => {
    serve({ 'GET /acme/certificates': [ACTIVE], 'GET /acme/account': null })
    const page = await open('settings:read')
    expect(page.findAll('button')).toHaveLength(0)
  })
})
