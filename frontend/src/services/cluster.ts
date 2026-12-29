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

/** Whether a node can send from an address, directly or through a proxy (spec 021). */
export interface ProxyRoute {
  node_id: string
  ip: string
  owner_node: string | null
  endpoint: string | null
  state: 'works' | 'no_proxy' | 'unreachable' | 'not_a_proxy' | 'login_required' | 'address_missing' | 'unknown'
  level: 'ok' | 'warning' | 'failed' | 'unknown'
  detail: string
  advice: string
  checked_at: string | null
}

export const fetchProxyRoutes = async (): Promise<ProxyRoute[]> =>
  (await apiFetch<{ data: ProxyRoute[] }>('/cluster/proxy-routes')).data

/** A program that Iris needs on a node (spec 022). */
export interface NodeService {
  service: 'kumomta' | 'rspamd' | 'kumo_proxy'
  /** null: it is not needed there. */
  level: ProxyRoute['level'] | null
  detail: string
  advice: string
}

export interface NodeServices {
  node_id: string
  checked_at: string | null
  services: NodeService[]
}

export const fetchNodeServices = async (): Promise<NodeServices[]> =>
  (await apiFetch<{ data: NodeServices[] }>('/cluster/services')).data

/** A server that holds a copy of the database (spec 032). */
export interface DatabaseServer {
  address: string
  role: 'primary' | 'unconfirmed' | 'standby' | 'outdated' | 'foreign' | 'unreachable'
  behind_secs: number | null
  behind_bytes: number | null
  level: 'ok' | 'warning' | 'failed'
  detail: string
  advice: string
}

/** Whether Iris moves the database by itself (spec 033). */
export interface AutoSwitch {
  on: boolean
  switches: number
  pending: string | null
  level: DatabaseServer['level']
  detail: string
  advice: string
}

export interface DatabaseServers {
  /** Empty if Iris was given only one server. */
  data: DatabaseServer[]
  /** Only with three servers. */
  auto: AutoSwitch | null
}

export const fetchDatabaseServers = (): Promise<DatabaseServers> => apiFetch<DatabaseServers>('/cluster/database')

/** A member of the Valkey cluster (spec 034). */
export interface ValkeyMember {
  address: string
  role: 'main' | 'copy'
  copy_of: string | null
  level: DatabaseServer['level']
  detail: string
  advice: string
}

export interface ValkeyMembers {
  /** Empty with a single Valkey. */
  data: ValkeyMember[]
  /** The cluster as a whole. */
  state: Pick<ValkeyMember, 'level' | 'detail' | 'advice'> | null
}

export const fetchValkeyMembers = (): Promise<ValkeyMembers> => apiFetch<ValkeyMembers>('/cluster/valkey')
