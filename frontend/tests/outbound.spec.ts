import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'

// Mock the outbound service so the component tests don't hit the network.
vi.mock('../src/services/outbound', () => ({
  previewConfig: vi.fn(),
  configStatus: vi.fn(),
  applyConfig: vi.fn(),
  serviceControl: vi.fn(),
  listResource: vi.fn(),
  createResource: vi.fn(),
}))

import KumoConfig from '../src/pages/operations/KumoConfig.vue'
import { applyConfig, configStatus, previewConfig } from '../src/services/outbound'
import { useAuthStore } from '../src/stores/auth'
import type { CurrentUser } from '../src/stores/auth'

const owner: CurrentUser = {
  id: 'u1',
  email: 'owner@b.c',
  roles: ['owner'],
  permissions: ['*'],
}

describe('KumoConfig page', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('renders the preview and a drift warning, and applies', async () => {
    const auth = useAuthStore()
    auth.user = owner

    vi.mocked(previewConfig).mockResolvedValue({
      content: "kumo.on('init', function() end)\n",
      checksum: 'abc123def456',
      init_checksum: 'init99',
      lint_issues: [],
      valid: true,
    })
    vi.mocked(configStatus).mockResolvedValue({
      data: {
        drift: true,
        restart_required: true,
        applied_checksum: 'old',
        current_checksum: 'abc123def456',
        valid: true,
      },
    })
    vi.mocked(applyConfig).mockResolvedValue({
      request_id: 'r1',
      status: 'applied',
      applied_path: '/tmp/policy.lua',
      restarted: true,
      manual_restart_required: false,
      summary: 'ok',
    })

    const wrapper = mount(KumoConfig)
    await flushPromises()

    expect(wrapper.text()).toContain("kumo.on('init'")
    expect(wrapper.text()).toContain('restart') // drift warning mentions restart

    const applyBtn = wrapper.findAll('button').find((b) => b.text().includes('Apply'))
    expect(applyBtn, 'Apply button should render').toBeTruthy()
    await applyBtn!.trigger('click')
    await flushPromises()
    expect(applyConfig).toHaveBeenCalledOnce()
    expect(wrapper.text()).toContain('restarted')
  })

  it('disables apply when the policy is invalid', async () => {
    const auth = useAuthStore()
    auth.user = owner
    vi.mocked(previewConfig).mockResolvedValue({
      content: 'broken(',
      checksum: 'x',
      init_checksum: 'y',
      lint_issues: ['unexpected token'],
      valid: false,
    })
    vi.mocked(configStatus).mockResolvedValue({
      data: { drift: true, restart_required: false, applied_checksum: '', current_checksum: 'x', valid: false },
    })

    const wrapper = mount(KumoConfig)
    await flushPromises()

    expect(wrapper.text()).toContain('unexpected token')
    const applyBtn = wrapper.findAll('button').find((b) => b.text().includes('Apply'))
    expect(applyBtn?.attributes('disabled')).toBeDefined()
  })
})
