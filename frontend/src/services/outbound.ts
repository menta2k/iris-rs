// US2 outbound config + kumo-config API calls.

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

export async function postAction(path: string): Promise<void> {
  await apiFetch(path, { method: 'POST' })
}

export interface KumoPreview {
  content: string
  checksum: string
  init_checksum: string
  lint_issues: string[]
  valid: boolean
}

export interface KumoStatus {
  drift: boolean
  restart_required: boolean
  applied_checksum: string
  current_checksum: string
  valid: boolean
}

export interface ApplyReply {
  request_id: string
  status: string
  applied_path: string
  restarted: boolean
  manual_restart_required: boolean
  summary: string
}

export async function previewConfig(): Promise<KumoPreview> {
  return apiFetch<KumoPreview>('/kumo-config/preview')
}

export async function configStatus(): Promise<{ data: KumoStatus }> {
  return apiFetch<{ data: KumoStatus }>('/kumo-config/status')
}

export async function applyConfig(): Promise<ApplyReply> {
  return apiFetch<ApplyReply>('/kumo-config/apply', { method: 'POST' })
}
