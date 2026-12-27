import { apiFetch } from './http'

export type QueueStatus = 'active' | 'suspended' | 'partly_suspended'
export type QueueActionName = 'suspend' | 'resume' | 'bounce' | 'retry'

export interface QueueRow {
  name: string
  messages: number
  status: QueueStatus
  /** Null if the number an hour ago is not known. */
  growth_1h: number | null
  oldest_at: string | null
  next_attempt_at: string | null
  /** Made in Iris; `until` null: until resumed. */
  suspension: { until: string | null; by: string; reason: string } | null
  /** Every node that has it, whatever the filter. */
  nodes: { node_id: string; messages: number; status: QueueStatus }[]
}

export interface QueueNode {
  node_id: string
  seen_at: string | null
  stale: boolean
  error: string | null
}

export interface QueuePage {
  data: QueueRow[]
  meta: { total: number; messages: number; page: number; page_size: number; nodes: QueueNode[] }
}

export interface QueueError {
  response: string
  count: number
  last_at: string
}

export interface NodeResult {
  node_id: string
  state: 'done' | 'failed' | 'expired' | 'running' | 'pending'
  result: string | null
}

export interface QueueActionBody {
  action: QueueActionName
  queue: string
  node?: string
  duration_secs?: number
  reason?: string
}

export function fetchQueues(q: {
  page: number
  pageSize: number
  search?: string
  node?: string
}): Promise<QueuePage> {
  const params = new URLSearchParams({ page: String(q.page), page_size: String(q.pageSize) })
  if (q.search) params.set('search', q.search)
  if (q.node) params.set('node', q.node)
  return apiFetch<QueuePage>(`/queues?${params}`)
}

export const fetchQueueErrors = (
  name: string,
): Promise<{ data: QueueError[]; recorded: boolean }> =>
  apiFetch(`/queues/${encodeURIComponent(name)}/errors`)

export const forgetQueueNode = (nodeId: string): Promise<void> =>
  apiFetch(`/queues/nodes/${encodeURIComponent(nodeId)}`, { method: 'DELETE' })

export async function runQueueAction(
  body: QueueActionBody,
): Promise<{ summary: string; nodes: NodeResult[] }> {
  const reply = await apiFetch<{ data: { summary: string; nodes: NodeResult[] } }>(
    '/queues/action',
    { method: 'POST', body },
  )
  return reply.data
}

export interface QueueParts {
  campaign: string
  tenant: string
  domain: string
  routing: string
}

/** The parts of `campaign:tenant@domain!routing_domain`; missing ones are empty. */
export function parseQueue(name: string): QueueParts {
  const at = name.indexOf('@')
  if (at === -1) return { campaign: '', tenant: '', domain: name, routing: '' }
  const [left, right] = [name.slice(0, at), name.slice(at + 1)]
  const colon = left.indexOf(':')
  const bang = right.indexOf('!')
  return {
    campaign: colon === -1 ? '' : left.slice(0, colon),
    tenant: left.slice(colon + 1),
    domain: bang === -1 ? right : right.slice(0, bang),
    routing: bang === -1 ? '' : right.slice(bang + 1),
  }
}

/** `3 min`, `5 h`, `2 d`: how far a time is from now. */
export function formatSpan(time: string, now = Date.now()): string {
  const minutes = Math.round(Math.abs(now - new Date(time).getTime()) / 60_000)
  if (minutes < 1) return '< 1 min'
  if (minutes < 60) return `${minutes} min`
  if (minutes < 48 * 60) return `${Math.round(minutes / 60)} h`
  return `${Math.round(minutes / 1440)} d`
}
