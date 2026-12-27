import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'

// Mock the outbound service so the component tests don't hit the network.
vi.mock('../src/services/simulator', () => ({ fetchTests: vi.fn(async () => []) }))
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
import { ApiError } from '../src/services/http'

const RouterLink = { props: ['to'], template: '<a :href="to"><slot /></a>' }
const DeploymentPanel = { template: '<div />', methods: { load: () => undefined } }
const mountPage = () => mount(KumoConfig, { global: { stubs: { RouterLink, DeploymentPanel } } })
const noChanges = { revision: 'r1', active_version: null, changes: [], restart_required: false }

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
      ...noChanges,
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
      status: 'applied',
      restarted: true,
      manual_restart_required: false,
      summary: 'ok',
      version: 4,
      version_created: true,
    })

    const wrapper = mountPage()
    await flushPromises()

    expect(wrapper.text()).toContain("kumo.on('init'")
    expect(wrapper.text()).toContain('restart') // drift warning mentions restart

    const applyBtn = wrapper.findAll('button').find((b) => b.text().includes('Apply'))
    expect(applyBtn, 'Apply button should render').toBeTruthy()
    await wrapper.find('input').setValue(' why ')
    await applyBtn!.trigger('click')
    await flushPromises()
    expect(vi.mocked(applyConfig).mock.calls).toEqual([['r1', 'why', undefined]])
    expect(wrapper.text()).toContain('Saved as v4')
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
      ...noChanges,
    })
    vi.mocked(configStatus).mockResolvedValue({
      data: { drift: true, restart_required: false, applied_checksum: '', current_checksum: 'x', valid: false },
    })

    const wrapper = mountPage()
    await flushPromises()

    expect(wrapper.text()).toContain('unexpected token')
    const applyBtn = wrapper.findAll('button').find((b) => b.text().includes('Apply'))
    expect(applyBtn?.attributes('disabled')).toBeDefined()
  })

  it('shows the new changes when the reviewed ones are outdated', async () => {
    useAuthStore().user = owner
    const change = {
      entity: 'vmta',
      name: 'mta-1',
      change: 'changed' as const,
      fields: [{ field: 'ip_address', old: '10.0.0.1', new: '10.0.0.2' }],
      restorable: true,
    }
    const before = {
      content: '',
      checksum: 'x',
      init_checksum: 'y',
      lint_issues: [],
      valid: true,
      ...noChanges,
      active_version: 3,
    }
    vi.mocked(previewConfig)
      .mockResolvedValueOnce(before)
      .mockResolvedValue({
        ...before,
        revision: 'r2',
        changes: [change],
        nodes: [
          { node_id: 'n1', changed: false, restart_required: false },
          { node_id: 'n2', changed: true, restart_required: true },
        ],
      })
    vi.mocked(configStatus).mockResolvedValue({
      data: { drift: true, restart_required: false, applied_checksum: '', current_checksum: 'x', valid: true },
    })
    vi.mocked(applyConfig).mockRejectedValueOnce(new ApiError(409, 'REVISION_CHANGED', 'changed'))

    const wrapper = mountPage()
    await flushPromises()
    const apply = wrapper.findAll('button').find((b) => b.text().includes('Apply'))!
    await wrapper.find('input').setValue('my note')
    await apply.trigger('click')
    await flushPromises()

    expect(wrapper.find('[role=alert]').text()).toContain('nothing was applied')
    expect(wrapper.text()).toContain('Changes since v3')
    expect(wrapper.text()).toContain('10.0.0.2')
    expect(wrapper.find('.nodes').text()).toMatch(/n1\s*No change\s*n2\s*Restart/)
    expect((wrapper.find('input').element as HTMLInputElement).value).toBe('my note')
    expect(applyConfig).toHaveBeenCalledTimes(1)

    vi.mocked(applyConfig).mockResolvedValueOnce({
      status: 'published',
      summary: '',
      version: 4,
      version_created: false,
    })
    await apply.trigger('click')
    await flushPromises()
    expect(applyConfig).toHaveBeenLastCalledWith('r2', 'my note', undefined)
    expect(wrapper.text()).toContain('Every node installs it')
    expect(wrapper.find('[role=alert]').exists()).toBe(false)
  })
})
