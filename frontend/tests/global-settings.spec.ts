import { useAuthStore } from '../src/stores/auth'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import Operations from '../src/pages/operations/Operations.vue'
import { apiFetch } from '../src/services/http'

const saved = {
  bounce_domain: 'bounce.example.com',
  suppression_ttl_secs: 2592000,
  auto_suppress_hard_bounces: true,
  soft_bounce_threshold: 5,
  fbl_require_verification: true,
  record_message_events: false,
}
const applies = {
  bounce_domain: 'apply',
  suppression_ttl_secs: 'live',
  auto_suppress_hard_bounces: 'live',
  soft_bounce_threshold: 'live',
  fbl_require_verification: 'live',
  record_message_events: 'apply',
}

async function open(): Promise<VueWrapper> {
  const wrapper = mount(Operations)
  await flushPromises()
  return wrapper
}

async function save(wrapper: VueWrapper): Promise<string> {
  await wrapper.findAll('button').find((b) => b.text() === 'Save settings')!.trigger('click')
  await flushPromises()
  return wrapper.find('[role="status"]').text()
}

describe('Global settings', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    useAuthStore().user = {id:'owner',email:'owner@example.test',roles:[],permissions:['settings:write']}
    vi.clearAllMocks()
    vi.mocked(apiFetch).mockImplementation(async (path: string, options?: { body?: unknown }) => {
      return { data: { ...saved, ...(options?.body as object | undefined) }, applies }
    })
  })

  it('states for each setting when it takes effect', async () => {
    const wrapper = await open()
    for (const [name, when] of Object.entries(applies)) {
      const text = wrapper.get(`[data-setting="${name}"]`).text()
      expect(text).toContain(when === 'apply' ? 'after Apply config' : 'within 10 seconds')
    }
  })

  it('asks for Apply config only when a setting needs it', async () => {
    const wrapper = await open()
    await wrapper.get('[data-setting="soft_bounce_threshold"] input').setValue(3)
    expect(await save(wrapper)).not.toContain('Apply config')

    await wrapper.get('[data-setting="bounce_domain"] input').setValue('b.example.com')
    expect(await save(wrapper)).toContain('Apply config')
    expect(await save(wrapper)).not.toContain('Apply config')

    await wrapper.get('[data-setting="record_message_events"] input').setValue(true)
    expect(await save(wrapper)).toContain('Apply config to start recording')
  })
})
