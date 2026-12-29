// Spec 017: maintenance, and configurations that go through the cluster node by node.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'

const push = vi.fn()
vi.mock('vue-router', async (original) => ({
  ...(await original<typeof import('vue-router')>()),
  useRouter: () => ({ push }),
}))
vi.mock('../src/services/http', async (original) => ({
  ...(await original<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import ClusterHealth from '../src/pages/operations/ClusterHealth.vue'
import KumoConfig from '../src/pages/operations/KumoConfig.vue'
import type { Deployment, Maintenance, Turn } from '../src/services/cluster'
import { apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const api = vi.mocked(apiFetch)
const RouterLink = { props: ['to'], template: '<a :href="to"><slot /></a>' }
let page: VueWrapper
let replies: Record<string, unknown>

const turn = (node_id: string, state: Turn['state'], error: string | null = null): Turn => ({
  node_id,
  state,
  error,
  started_at: null,
  installed_at: null,
  healthy_since: null,
  finished_at: null,
})

const deployment = (state: Deployment['state'], nodes: Turn[], reason: string | null = null): Deployment => ({
  id: 9,
  version: 5,
  previous_version: 4,
  state,
  soak_secs: 30,
  reason,
  created_by: 'me@b.c',
  created_at: '2026-12-27T10:00:00Z',
  finished_at: null,
  nodes,
})

function node(node_id: string, maintenance: Partial<Maintenance> | null = null): object {
  const base = { since: '2026-12-27T10:00:00Z', by: 'me@b.c', reason: 'new kernel' }
  return {
    node_id,
    hostname: '',
    proxy_endpoint: null,
    adopted_epoch: 1,
    adopted_checksum: 'abc',
    policy_format_supported: 1,
    config_state: 'in_sync',
    maintenance: maintenance && { ...base, ...maintenance },
  }
}

function cluster(...nodes: object[]): void {
  replies['/cluster/status'] = {
    data: { enabled: true, leader_id: 'n1', term: 1, has_quorum: true, nodes: [], config_nodes: nodes },
  }
}

async function open(component: object): Promise<void> {
  page = mount(component, { global: { stubs: { RouterLink } } })
  await flushPromises()
}

const button = (text: string) => page.findAll('button').find((b) => b.text().includes(text))
async function click(text: string): Promise<void> {
  await button(text)!.trigger('click')
  await flushPromises()
}
const sent = (method: string) =>
  api.mock.calls.filter(([, o]) => o?.method === method).map(([path, o]) => [path, o?.body])

beforeEach(() => {
  vi.clearAllMocks()
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'me@b.c', roles: ['owner'], permissions: ['*'] }
  replies = {
    '/cluster/buffer': { data: { pending_count: 0, postgres_reachable: true } },
    '/cluster/deployments': { data: [] },
    '/cluster/database': { data: [], auto: null },
    '/cluster/valkey': { data: [], state: null },
    '/kumo-config/preview': {
      content: 'policy',
      checksum: 'abc123def456',
      lint_issues: [],
      valid: true,
      revision: 'r1',
      active_version: 4,
      changes: [],
      nodes: ['n1', 'n2', 'n3'].map((node_id) => ({ node_id, changed: true, restart_required: false })),
    },
    '/kumo-config/status': { data: { drift: true, behind: [] } },
    '/kumo-config/apply': { status: 'published', version: 5, version_created: true, deployment_id: 9 },
  }
  api.mockImplementation((path: string) => Promise.resolve(replies[path]) as never)
})

afterEach(() => page.unmount())

it('asks before it applies routes that do not work', async () => {
  const preview = replies['/kumo-config/preview'] as Record<string, unknown>
  preview.route_problems = ['n1 cannot send from 192.0.2.2: n2 has no proxy endpoint.']
  await open(KumoConfig)
  expect(page.text()).toContain('n2 has no proxy endpoint')
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
  await click('Apply configuration')
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('cannot send from all addresses'))
  expect(sent('POST').filter(([path]) => path === '/kumo-config/apply')).toEqual([])
})

describe('maintenance', () => {
  it('shows how far each node is', async () => {
    cluster(
      node('n1'),
      node('n2', { state: 'draining', messages: 1200 }),
      node('n3', { state: 'empty', messages: 0 }),
      node('n4', { state: 'unknown', messages: null }),
    )
    await open(ClusterHealth)
    const text = page.text()
    expect(text).toContain('In service')
    expect(text).toContain(`${(1200).toLocaleString()} messages left`)
    expect(text).toContain('Empty, can be switched off')
    expect(text).toContain('Maintenance, does not report')
    expect(text).toContain('new kernel')
  })

  it('starts with a reason and asks before the last node', async () => {
    cluster(node('n1'), node('n2', { state: 'empty', messages: 0 }))
    await open(ClusterHealth)
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    api.mockImplementationOnce(() => Promise.reject(new ApiError(409, 'LAST_NODE', 'last')))
    await click('Start maintenance')
    await page.get('input[aria-label="Reason"]').setValue(' disk ')
    await click('Stop accepting mail')
    expect(confirm).toHaveBeenCalledOnce()
    const body = { enabled: true, reason: 'disk' }
    expect(sent('PUT')).toEqual([
      ['/cluster/nodes/n1/maintenance', { ...body, confirm_last: false }],
      ['/cluster/nodes/n1/maintenance', { ...body, confirm_last: true }],
    ])
    await click('End maintenance')
    expect(sent('PUT')[2]).toEqual(['/cluster/nodes/n2/maintenance', { enabled: false }])
  })

  it('does not call a node empty that still accepts mail', async () => {
    cluster(node('n1', { state: 'accepting', messages: 0 }), node('n2'))
    await open(ClusterHealth)
    expect(page.text()).toContain('Still accepts mail')
  })

  it('keeps the error of an action when it looks again', async () => {
    vi.useFakeTimers()
    try {
      cluster(node('n1', { state: 'draining', messages: 3 }), node('n2'))
      await open(ClusterHealth)
      const answer = api.getMockImplementation()!
      api.mockImplementation((path, o) =>
        o?.method === 'PUT' ? Promise.reject(new Error('no leader')) : answer(path, o),
      )
      await click('End maintenance')
      await vi.advanceTimersByTimeAsync(10_000)
      expect(page.get('[role="alert"]').text()).toBe('no leader')
    } finally {
      vi.useRealTimers()
    }
  })

  it('is not offered with one node or without the permission', async () => {
    cluster(node('n1'))
    await open(ClusterHealth)
    expect(button('Start maintenance')).toBeUndefined()
    page.unmount()
    useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['cluster:read'] }
    cluster(node('n1'), node('n2'))
    await open(ClusterHealth)
    expect(button('Start maintenance')).toBeUndefined()
  })
})

describe('node by node', () => {
  it('applies in the chosen order', async () => {
    await open(KumoConfig)
    await page.findAll('input[type="radio"]')[1].setValue(true)
    await page.get('select').setValue('n2')
    await page.get('input[type="number"]').setValue(60)
    replies['/cluster/deployments'] = {
      data: [deployment('running', [turn('n2', 'installing'), turn('n1', 'waiting')])],
    }
    await click('Apply configuration')
    expect(sent('POST')[0][1]).toMatchObject({
      rollout: { mode: 'one_by_one', soak_secs: 60, order: ['n2', 'n1', 'n3'] },
    })
    expect(page.text()).toContain('The nodes install it one after the other.')
    expect(page.text()).toContain('v5 is being installed node by node')
    expect(button('Apply configuration')!.attributes('disabled')).toBeDefined()
  })

  it('applies to all at once by default', async () => {
    await open(KumoConfig)
    await click('Apply configuration')
    expect(sent('POST')[0][1]).toEqual({ expected_revision: 'r1', note: '' })
  })

  it('offers what can be done about a node that failed', async () => {
    const nodes = [turn('n1', 'failed', 'no key'), turn('n2', 'waiting')]
    replies['/cluster/deployments'] = { data: [deployment('stopped', nodes, 'n1: no key')] }
    await open(KumoConfig)
    expect(page.get('.deployment [role="alert"]').text()).toContain('n1: no key')
    await click('Try n1 again')
    await click('Continue without it')
    await click('Cancel and restore v4')
    expect(sent('POST').map(([path]) => path)).toEqual(
      ['retry', 'skip', 'cancel'].map((a) => `/cluster/deployments/9/${a}`),
    )
    expect(push).toHaveBeenCalledWith('/operations/config-history')
  })

  it('says which nodes do not use the active configuration until they do', async () => {
    vi.useFakeTimers()
    try {
      replies['/kumo-config/status'] = { data: { drift: false, behind: ['n1'] } }
      await open(KumoConfig)
      expect(page.text()).toContain('Not on every node: n1 still uses an earlier configuration')
      expect(page.text()).not.toContain('up to date')
      replies['/kumo-config/status'] = { data: { drift: false, behind: [] } }
      await vi.advanceTimersByTimeAsync(3000)
      expect(page.text()).toContain('Applied config is up to date.')
    } finally {
      vi.useRealTimers()
    }
  })

  it('offers node by node only to those who can end it', async () => {
    useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions: ['vmta:read', 'vmta:write'] }
    await open(KumoConfig)
    expect(button('Apply configuration')).toBeDefined()
    expect(page.find('input[type="radio"]').exists()).toBe(false)
  })

  it('does not show an old one on the page for applying', async () => {
    replies['/cluster/deployments'] = { data: [deployment('done', [turn('n1', 'done')])] }
    await open(KumoConfig)
    expect(page.find('.deployment').exists()).toBe(false)
    page.unmount()
    cluster(node('n1'), node('n2'))
    await open(ClusterHealth)
    expect(page.get('.deployment').text()).toContain('v5 was installed node by node')
    expect(page.find('.deployment button').exists()).toBe(false)
  })

  it('looks again while it runs', async () => {
    vi.useFakeTimers()
    try {
      replies['/cluster/deployments'] = { data: [deployment('running', [turn('n1', 'checking')])] }
      await open(KumoConfig)
      replies['/cluster/deployments'] = { data: [deployment('done', [turn('n1', 'done')])] }
      await vi.advanceTimersByTimeAsync(3000)
      expect(page.text()).toContain('v5 was installed node by node')
      expect(button('Apply configuration')!.attributes('disabled')).toBeUndefined()
    } finally {
      vi.useRealTimers()
    }
  })
})
