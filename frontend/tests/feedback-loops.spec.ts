import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/', query: {}, params: {}, meta: { resource: 'feedbackLoops' } }),
}))

import CrudList from '../src/pages/outbound/CrudList.vue'
import { apiFetch } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const loops = [
  { id: 'a', domain: 'a.test', endpoint: 'x', require_verification: true, verified: false },
  { id: 'b', domain: 'b.test', endpoint: 'x', require_verification: true, verified: true },
]

async function open(permissions: string[]) {
  useAuthStore().user = { id: 'u', email: 'o@b.c', roles: [], permissions }
  const wrapper = mount(CrudList)
  await flushPromises()
  return wrapper.findAll('button').filter((b) => b.text() === 'Verify')
}

describe('Feedback loop verification', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
    vi.mocked(apiFetch).mockResolvedValue({ data: loops })
    vi.spyOn(window, 'confirm').mockReturnValue(true)
  })

  it('verifies an unverified loop', async () => {
    const buttons = await open(['*'])
    expect(buttons).toHaveLength(1)
    await buttons[0].trigger('click')
    expect(apiFetch).toHaveBeenCalledWith('/feedback-loops/a/verify', { method: 'POST' })
  })

  it('is not offered without the permission', async () => {
    expect(await open(['mail:read'])).toHaveLength(0)
  })
})
