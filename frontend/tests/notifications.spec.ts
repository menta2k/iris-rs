import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Notifications from '../src/pages/operations/Notifications.vue'
import { ApiError, apiFetch, type RequestOptions } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const MAIL = {
  id: 'n1', name: 'ops', kind: 'email', target: 'ops@example.com', enabled: true, has_secret: true,
  config: { smtp_host: 'smtp.example.com', smtp_port: 465, security: 'tls', username: 'u', from: 'i@example.com' },
}

function serve(replies: Record<string, unknown>): void {
  vi.mocked(apiFetch).mockImplementation(async (path: string, o?: RequestOptions) => {
    const reply = replies[`${o?.method ?? 'GET'} ${path}`] ?? []
    if (reply instanceof Error) throw reply
    return { data: reply } as never
  })
}

async function open(...permissions: string[]): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const page = mount(Notifications)
  await flushPromises()
  return page
}

async function press(page: VueWrapper, text: string): Promise<void> {
  await page.findAll('button').find((b) => b.text() === text)!.trigger('click')
  await flushPromises()
}

describe('Notifications page', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.mocked(apiFetch).mockReset()
  })

  it.each([
    [{ answer: '250 queued' }, 'Accepted: 250 queued'],
    [{ simulated: true }, 'nothing was sent'],
    [new ApiError(502, 'upstream', 'mail server: 550 no'), 'mail server: 550 no'],
  ])('shows what happened to a test', async (reply, text) => {
    serve({ 'GET /notification-channels': [MAIL], 'POST /notification-channels/n1/test': reply })
    const page = await open('settings:read', 'settings:write')
    await press(page, 'Send test')
    expect(page.find('[role=status]').text()).toContain(text)
  })

  it('keeps the stored password unless a new one is entered', async () => {
    serve({ 'GET /notification-channels': [MAIL] })
    const page = await open('settings:read', 'settings:write')
    await press(page, 'Edit')
    await page.find('form').trigger('submit')
    await flushPromises()
    const [, options] = await vi.waitFor(() => {
      const { calls } = vi.mocked(apiFetch).mock
      const call = calls.find(([path]) => path === '/notification-channels/n1')
      if (!call) throw new Error('not saved yet')
      return call
    })
    expect(options?.method).toBe('PUT')
    expect(options?.body).toEqual({
      name: 'ops', kind: 'email', target: 'ops@example.com', enabled: true, config: MAIL.config,
    })
  })

  it('adds a signed webhook', async () => {
    serve({})
    const page = await open('settings:read', 'settings:write')
    await press(page, 'Add channel')
    await page.find('form input[type=text]').setValue('hook')
    await page.find('form select').setValue('webhook')
    await page.find('form input[type=url]').setValue('https://hooks.example/x')
    await page.find('form input[type=password]').setValue('a-long-enough-secret')
    await page.find('form').trigger('submit')
    expect(apiFetch).toHaveBeenCalledWith('/notification-channels', {
      method: 'POST',
      body: {
        name: 'hook', kind: 'webhook', target: 'https://hooks.example/x', config: {}, enabled: true,
        secret: 'a-long-enough-secret',
      },
    })
  })

  it('offers no changes to readers', async () => {
    serve({ 'GET /notification-channels': [MAIL] })
    expect((await open('settings:read')).findAll('button')).toHaveLength(0)
  })
})
