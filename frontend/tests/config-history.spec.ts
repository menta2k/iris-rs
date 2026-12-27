import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'

const query: Record<string, string> = {}
vi.mock('vue-router', async (original) => ({
  ...(await original<typeof import('vue-router')>()),
  useRoute: () => ({ query }),
}))
vi.mock('../src/services/configHistory', async (original) => ({
  ...(await original<typeof import('../src/services/configHistory')>()),
  listVersions: vi.fn(),
  getVersion: vi.fn(),
  compareVersions: vi.fn(),
  restorePlan: vi.fn(),
  restoreVersion: vi.fn(),
}))

import ConfigDiff from '../src/components/ConfigDiff.vue'
import ConfigHistory from '../src/pages/operations/ConfigHistory.vue'
import * as api from '../src/services/configHistory'
import { ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const RouterLink = { props: ['to'], template: '<a :href="to"><slot /></a>' }

const version = (n: number, more: Partial<api.ConfigVersion> = {}): api.ConfigVersion => ({
  version: n,
  created_at: '2027-01-01T10:00:00Z',
  author: 'op@example.com',
  note: null,
  summary: {},
  restored_from: null,
  active: false,
  ...more,
})
const change: api.Difference = {
  entity: 'vmta',
  name: 'mta-1',
  change: 'changed',
  fields: [{ field: 'ip_address', old: '10.0.0.1', new: '10.0.0.2' }],
  restorable: true,
}
const plan: api.RestorePlan = {
  from_version: 1,
  base_revision: 'base-1',
  changes: [change],
  disabled: [{ entity: 'listener', name: 'extra' }],
  removed: [{ entity: 'tls_policy', name: 'new.example' }],
  obstacles: [],
  not_restorable: [{ ...change, entity: 'global', name: 'Settings', restorable: false }],
}

async function open(permissions = ['*']): Promise<VueWrapper> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  const wrapper = mount(ConfigHistory, { global: { stubs: { RouterLink } } })
  await flushPromises()
  return wrapper
}

async function click(wrapper: VueWrapper, text: string): Promise<void> {
  const label = (b: { text(): string; attributes(n: string): string | undefined }) =>
    b.attributes('aria-label') ?? b.text()
  await wrapper.findAll('button').find((b) => label(b) === text)!.trigger('click')
  await flushPromises()
}

beforeEach(() => {
  setActivePinia(createPinia())
  vi.resetAllMocks()
  const active = version(2, { active: true, note: 'why', summary: { vmta: { added: 2 } } })
  vi.mocked(api.listVersions).mockResolvedValue({
    data: [active, version(1)],
    meta: { total: 2 },
  })
  vi.mocked(api.getVersion).mockResolvedValue({
    ...active,
    content: '',
    nodes: [
      { node_id: 'n1', adopted: true },
      { node_id: 'n2', adopted: false },
    ],
  })
  vi.mocked(api.restorePlan).mockResolvedValue(plan)
})

describe('Config history', () => {
  it('lists versions, and where the active one is in use', async () => {
    const text = (await open()).text()
    expect(text).toContain('2 VMTAs added')
    expect(text).toContain('why')
    expect(text).toMatch(/n1\s*In use\s*n2\s*Not yet in use/)
  })

  it('says so when nothing was applied yet', async () => {
    vi.mocked(api.listVersions).mockResolvedValue({ data: [], meta: { total: 0 } })
    expect((await open()).text()).toContain('Nothing was applied yet')
  })

  it('compares a version with the one before', async () => {
    vi.mocked(api.compareVersions).mockResolvedValue({
      changes: [change],
      policy_diff: '--- v1\n+++ v2\n@@ -1 +1 @@\n-a\n+b\n',
      notes: ['a note'],
    })
    const wrapper = await open()
    await click(wrapper, 'What changed in v2')
    expect(api.compareVersions).toHaveBeenCalledWith(1, 2)
    const text = wrapper.find('[aria-label=Comparison]').text()
    for (const part of ['v1 → v2', 'mta-1', 'ip address', '10.0.0.2', 'a note']) {
      expect(text).toContain(part)
    }
    expect(wrapper.find('pre .add').text().trim()).toBe('+b')
    await wrapper.find('form').trigger('submit')
    expect(api.compareVersions).toHaveBeenLastCalledWith(2, 'pending')
  })

  it('opens the changes of the version in the address', async () => {
    query.version = '2'
    vi.mocked(api.compareVersions).mockResolvedValue({ changes: [change], policy_diff: '', notes: [] })
    const wrapper = await open()
    delete query.version
    expect(api.compareVersions).toHaveBeenCalledWith(1, 2)
    expect(wrapper.find('[aria-label=Comparison]').text()).toContain('v1 → v2')
  })

  it('restores after showing what happens', async () => {
    const wrapper = await open()
    await click(wrapper, 'Restore v1')
    const panel = wrapper.find('[aria-label=Restore]')
    for (const part of ['disabled', 'Listener extra', 'deleted', 'new.example', 'not restored (1)']) {
      expect(panel.text()).toContain(part)
    }
    expect(api.restoreVersion).not.toHaveBeenCalled()
    await click(wrapper, 'Restore')
    expect(api.restoreVersion).toHaveBeenCalledWith(1, 'base-1')
    expect(wrapper.find('[role=status]').text()).toContain('v1 is restored, but not applied')
  })

  it('does not offer a restore with obstacles or without permission', async () => {
    vi.mocked(api.restorePlan).mockResolvedValue({
      ...plan,
      obstacles: [{ code: 'DKIM_KEY_MISSING', message: 'the key of example.com is gone' }],
    })
    const wrapper = await open()
    await click(wrapper, 'Restore v1')
    const panel = wrapper.find('[aria-label=Restore]')
    expect(panel.text()).toContain('the key of example.com is gone')
    expect(panel.findAll('button').map((b) => b.text())).toEqual(['Close'])
    expect((await open(['vmta:read'])).text()).not.toContain('Restore')
  })

  it('shows a new plan when the configuration changed meanwhile', async () => {
    vi.mocked(api.restoreVersion).mockRejectedValue(new ApiError(409, 'REVISION_CHANGED', 'x'))
    const wrapper = await open()
    await click(wrapper, 'Restore v1')
    vi.mocked(api.restorePlan).mockResolvedValue({ ...plan, base_revision: 'base-2' })
    await click(wrapper, 'Restore')
    expect(wrapper.find('[role=alert]').text()).toContain('nothing was restored')
    await click(wrapper, 'Restore')
    expect(api.restoreVersion).toHaveBeenLastCalledWith(1, 'base-2')
  })
})

describe('Config differences', () => {
  it('are readable', () => {
    const fields = [
      { field: 'enabled', old: true, new: false },
      { field: 'members', old: [], new: ['a (weight 1)', 'b (weight 2)'] },
      { field: 'egress_identity', old: null, new: 'x' },
    ]
    const text = mount(ConfigDiff, { props: { changes: [{ ...change, fields }] } }).text()
    expect(text).toMatch(/enabled\s*yes → no/)
    expect(text).toMatch(/members\s*empty → a \(weight 1\), b \(weight 2\)/)
    expect(mount(ConfigDiff, { props: { changes: [] } }).text()).toBe('No differences.')
  })

  it('are summarized', () => {
    const summary = { vmta: { added: 1 }, listener: { changed: 1, removed: 2 }, global: { changed: 1 } }
    expect(api.summaryText(summary)).toBe(
      '1 VMTA added, 1 listener changed, 2 listeners removed, settings from the configuration file changed',
    )
  })
})
