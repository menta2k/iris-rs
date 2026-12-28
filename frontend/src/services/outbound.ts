// US2 outbound config + kumo-config API calls.

import type { Difference, NodeEffect } from './configHistory'
import { apiFetch } from './http'

export interface ListReply<T> {
  data: T[]
}

export async function listResource<T>(path: string): Promise<T[]> {
  const reply = await apiFetch<ListReply<T>>(path)
  return reply.data
}

export async function updateResource<T>(path: string, id: string, body: unknown): Promise<T> {
  const reply = await apiFetch<{ data: T }>(`${path}/${id}`, { method: 'PATCH', body })
  return reply.data
}

export async function createResource<T>(path: string, body: unknown): Promise<T> {
  const reply = await apiFetch<{ data: T }>(path, { method: 'POST', body })
  return reply.data
}

/** Upsert a record via `PUT /path` (keyed on a natural field in the body). */
export async function upsertResource<T>(path: string, body: unknown): Promise<T> {
  const reply = await apiFetch<{ data: T }>(path, { method: 'PUT', body })
  return reply.data
}

export async function postAction(path: string): Promise<void> {
  await apiFetch(path, { method: 'POST' })
}

/** POST an action endpoint and return its `data` payload (for a result message). */
export async function runResourceAction(path: string): Promise<Record<string, unknown>> {
  const reply = await apiFetch<{ data: Record<string, unknown> }>(path, { method: 'POST' })
  return reply.data ?? {}
}

export async function deleteResource(path: string, id: string): Promise<void> {
  await apiFetch(`${path}/${id}`, { method: 'DELETE' })
}

export interface KumoPreview {
  content: string
  checksum: string
  init_checksum: string
  lint_issues: string[]
  valid: boolean
  /** Identifies what is shown here; Apply refuses anything else. */
  revision: string
  active_version: number | null
  /** Compared with the active version. */
  changes: Difference[]
  restart_required: boolean
  /** Nodes that cannot send from an address, a sentence each. */
  route_problems?: string[]
  /** Only in a cluster. */
  nodes?: NodeEffect[]
}

export interface KumoStatus {
  drift: boolean
  restart_required: boolean
  applied_checksum: string
  current_checksum: string
  valid: boolean
  /** Nodes that do not use the active configuration. */
  behind: string[]
}

export interface ApplyReply {
  /** `published` in a cluster, where every node then installs its own policy. */
  status: 'applied' | 'published'
  restarted?: boolean
  manual_restart_required?: boolean
  summary: string
  version: number
  version_created: boolean
  /** Set if it goes through the cluster node by node. */
  deployment_id?: number | null
}

/** One node after the other; the next one when KumoMTA answered for `soak_secs`. */
export interface OneByOne {
  mode: 'one_by_one'
  soak_secs: number
  order: string[]
}

export async function previewConfig(): Promise<KumoPreview> {
  return apiFetch<KumoPreview>('/kumo-config/preview')
}

export async function configStatus(): Promise<{ data: KumoStatus }> {
  return apiFetch<{ data: KumoStatus }>('/kumo-config/status')
}

export async function applyConfig(
  expectedRevision: string,
  note: string,
  rollout?: OneByOne,
): Promise<ApplyReply> {
  const body = { expected_revision: expectedRevision, note, ...(rollout ? { rollout } : {}) }
  return apiFetch<ApplyReply>('/kumo-config/apply', { method: 'POST', body })
}

export interface ServiceControlResult {
  status: 'done'
  action: 'reload' | 'restart'
  node_id: string
  /** What the hook said. */
  summary: string
  simulated?: boolean
}
export interface ServiceControlReply {
  data: ServiceControlResult
}

/** Reload (hot) or restart the KumoMTA service process. Requires `service:control`. */
export async function serviceControl(action: 'reload' | 'restart'): Promise<ServiceControlReply> {
  return apiFetch<ServiceControlReply>('/service-control', { method: 'POST', body: { action } })
}

export function setSigning(id: string, enabled: boolean) {
  return apiFetch<{ data: { id: string; enabled: boolean } }>(`/dkim-domains/${id}/enabled`, {
    method: 'PATCH', body: { enabled },
  })
}
