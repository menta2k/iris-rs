// Spec 025: API keys.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import ApiKeyTable from '../src/components/ApiKeyTable.vue'
import ApiKeys from '../src/pages/security/ApiKeys.vue'
import { apiFetch } from '../src/services/http'

const key = { id: 'k1', name: 'ci', hint: 'iris_abcd', created_at: '2026-12-01T00:00:00Z', expires_at: null, last_used_at: null, expired: false }
const button = (page: ReturnType<typeof mount>, text: RegExp) => page.findAll('button').find((b) => text.test(b.text()))!

describe('API keys', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.mocked(apiFetch).mockReset()
    vi.mocked(apiFetch).mockImplementation(async (_path, options) =>
      ({ data: options?.method === 'POST' ? { ...key, key: 'iris_abcdSECRET' } : [key] }))
  })

  it('shows a new key once', async () => {
    const page = mount(ApiKeys)
    await flushPromises()
    await button(page, /New API key/).trigger('click')
    await page.get('input').setValue('ci')
    await page.get('form').trigger('submit')
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/auth/api-keys', { method: 'POST', body: { name: 'ci', expires_in_days: 90 } })
    expect(page.text()).toContain('iris_abcdSECRET')
    await button(page, /^Done/).trigger('click')
    expect(page.text()).not.toContain('SECRET')
    expect(page.text()).toContain('iris_abcd…')
  })

  it('leaves the expiry out for a key that never expires', async () => {
    const page = mount(ApiKeys)
    await button(page, /New API key/).trigger('click')
    await page.get('input').setValue('ci')
    await page.get('select').setValue(null)
    await page.get('form').trigger('submit')
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/auth/api-keys', { method: 'POST', body: { name: 'ci' } })
  })

  it('revokes after a question, also for another user', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    const page = mount(ApiKeyTable, { props: { user: 'u7' } })
    await flushPromises()
    await button(page, /^Revoke/).trigger('click')
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledTimes(1)
    confirm.mockReturnValue(true)
    await button(page, /^Revoke/).trigger('click')
    await flushPromises()
    expect(apiFetch).toHaveBeenCalledWith('/users/u7/api-keys/k1', { method: 'DELETE' })
  })

  it('offers nothing to readers', async () => {
    const page = mount(ApiKeyTable, { props: { user: 'u7', readonly: true } })
    await flushPromises()
    expect(page.findAll('button').filter((b) => /Revoke/.test(b.text()))).toHaveLength(0)
  })
})
