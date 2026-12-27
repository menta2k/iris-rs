// Nodes out of service, and configurations that go through the cluster node by node (spec 017).

import { apiFetch } from './http'

export interface Maintenance {
  since: string
  by: string
  reason: string
  /** `accepting`: the node has not said yet that it refuses mail. */
  state: 'accepting' | 'draining' | 'empty' | 'unknown'
  /** Null if the node does not report. */
  messages: number | null
}

export interface Turn {
  node_id: string
  state: 'waiting' | 'installing' | 'checking' | 'done' | 'failed' | 'skipped' | 'excluded'
  started_at: string | null
  installed_at: string | null
  healthy_since: string | null
  finished_at: string | null
  error: string | null
}

export interface Deployment {
  id: number
  version: number
  previous_version: number | null
  state: 'running' | 'stopped' | 'done' | 'cancelled'
  soak_secs: number
  reason: string | null
  created_by: string
  created_at: string
  finished_at: string | null
  nodes: Turn[]
}

export type Resolution = 'retry' | 'skip' | 'cancel'

export async function setMaintenance(
  nodeId: string,
  body: { enabled: boolean; reason?: string; confirm_last?: boolean },
): Promise<void> {
  await apiFetch(`/cluster/nodes/${encodeURIComponent(nodeId)}/maintenance`, { method: 'PUT', body })
}

export const listDeployments = async (): Promise<Deployment[]> =>
  (await apiFetch<{ data: Deployment[] }>('/cluster/deployments')).data

export async function resolveDeployment(id: number, action: Resolution): Promise<void> {
  await apiFetch(`/cluster/deployments/${id}/${action}`, { method: 'POST' })
}
