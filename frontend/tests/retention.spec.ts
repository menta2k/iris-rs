import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Retention from '../src/pages/operations/Retention.vue'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const DONE = {
  confirmed_at: '2026-12-01T00:00:00Z',
  last_run_at: '2026-12-02T00:00:00Z',
  last_result: [
    { table: 'mail_records', dropped: 3, compressed: 2, freed_bytes: 5 * 1024 * 1024, error: null },
    { table: 'audit_entries', dropped: 0, compressed: 0, freed_bytes: 0, error: 'lock timeout' },
  ],
}

async function open(state: object, ...permissions: string[]): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  vi.mocked(apiFetch).mockResolvedValue({ data: state })
  const page = mount(Retention, { global: { stubs: { CrudList: true } } })
  await flushPromises()
  return page
}

describe('Retention page', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.mocked(apiFetch).mockReset()
  })

  it('asks to confirm once after an upgrade', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    const page = await open({ confirmed_at: null, last_run_at: null, last_result: null }, 'settings:write')
    expect(page.text()).toContain('Nothing is deleted yet')
    expect(page.text()).not.toContain('Run now')
    await page.find('button').trigger('click')
    expect(apiFetch).toHaveBeenCalledTimes(1)
    confirm.mockReturnValue(true)
    await page.find('button').trigger('click')
    expect(apiFetch).toHaveBeenCalledWith('/retention/confirm', { method: 'POST' })
  })

  it('shows what the last run did', async () => {
    const page = await open(DONE, 'settings:write')
    expect(page.text()).toContain('3 chunks deleted, 2 compressed, 5.0 MiB freed')
    expect(page.text()).toContain('Stopped: lock timeout')
  })

  it('offers no run to readers', async () => {
    expect((await open(DONE, 'settings:read')).findAll('button')).toHaveLength(0)
  })
})
