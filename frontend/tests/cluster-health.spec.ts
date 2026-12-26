// T044 [US6] — the Cluster Health page renders leadership, quorum, nodes and
// the event backlog from /cluster/status + /cluster/buffer.
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

interface StatusData {
  enabled: boolean
  leader_id: string | null
  term: number
  has_quorum: boolean
  nodes: { node_id: string; role: string; membership_status: string; healthy: boolean }[]
}
interface BufferData {
  pending_count: number
  oldest_pending_age_seconds: number | null
  draining: boolean
  postgres_reachable: boolean
  backpressure_active: boolean
}

const status: StatusData = {
  enabled: true,
  leader_id: 'iris-2',
  term: 3,
  has_quorum: true,
  nodes: [{ node_id: 'iris-1', role: 'follower', membership_status: 'voting', healthy: true }],
}
const buffer: BufferData = {
  pending_count: 7,
  oldest_pending_age_seconds: null,
  draining: true,
  postgres_reachable: true,
  backpressure_active: false,
}

vi.mock('../src/services/http', () => ({
  ApiError: class ApiError extends Error {},
  apiFetch: vi.fn((path: string) => {
    if (path === '/cluster/status') return Promise.resolve({ data: status })
    if (path === '/cluster/buffer') return Promise.resolve({ data: buffer })
    return Promise.reject(new Error(`unexpected path ${path}`))
  }),
}))

import ClusterHealth from '../src/pages/operations/ClusterHealth.vue'

describe('ClusterHealth page', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
  })

  it('renders leader, term, quorum, nodes and backlog', async () => {
    const wrapper = mount(ClusterHealth)
    await flushPromises()
    const text = wrapper.text()

    expect(text).toContain('iris-2') // leader id
    expect(text).toContain('3') // term
    expect(text.toLowerCase()).toContain('present') // quorum badge
    expect(text).toContain('iris-1') // node row
    expect(text).toContain('7') // pending_count
    expect(text.toLowerCase()).toContain('reachable') // db status
  })
})
